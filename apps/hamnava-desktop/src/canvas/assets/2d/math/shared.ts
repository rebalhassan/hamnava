// Helpers the math assets share: reading the model's options, exact number text, and a few drawing bits.
import { type Pt, type Rect, type TextBox, line, overlap } from "../../../kit";
import { hint } from "../../../nearest";

/** The place keys every part takes besides its own options. */
const PLACE = ["id", "slot", "at", "span", "delay", "color", "near", "side"];

/** `o` as an options object, or a helpful Error naming the nearest real option for any key it does not know. */
export function options(o: unknown, call: string, keys: readonly string[], like: string): Record<string, unknown> {
  if (o === undefined || o === null) return {};
  if (typeof o !== "object" || Array.isArray(o)) throw new Error(`${call} takes one options object, like ${call}(${like})`);
  for (const k of Object.keys(o)) {
    if (!keys.includes(k) && !PLACE.includes(k)) {
      throw new Error(`${call} has no option "${k}": ${hint(k, keys)}its options are ${keys.join(", ")}; like ${call}(${like})`);
    }
  }
  return o as Record<string, unknown>;
}

/** The first of `keys` that `o` sets. */
export function pick(o: Record<string, unknown>, ...keys: string[]): unknown {
  for (const k of keys) if (o[k] !== undefined) return o[k];
  return undefined;
}

/** A number from a number or text like "3", "-2.5", "3/4", "-1 1/2" (a mixed number); NaN when it is not one. */
export function parseNumber(v: unknown): number {
  if (typeof v === "number") return v;
  if (typeof v !== "string") return NaN;
  const s = v.trim().replace(/[−–]/g, "-");
  const mixed = /^(-?)(\d+)\s+(\d+)\s*\/\s*(\d+)$/.exec(s);
  if (mixed) {
    const [, sign, whole, n, d] = mixed;
    if (Number(d) === 0) return NaN;
    return (sign ? -1 : 1) * (Number(whole) + Number(n) / Number(d));
  }
  const frac = /^(-?\d+(?:\.\d+)?)\s*\/\s*(\d+(?:\.\d+)?)$/.exec(s);
  if (frac) return Number(frac[2]) === 0 ? NaN : Number(frac[1]) / Number(frac[2]);
  return /^-?(\d+\.?\d*|\.\d+)$/.test(s) ? Number(s) : NaN;
}

/** A finite number from `v`, or an Error saying what `name` should be. */
export function finite(v: unknown, name: string, like: string): number {
  const n = parseNumber(v);
  if (!Number.isFinite(n)) throw new Error(`${name} must be a number, like ${like}; got ${JSON.stringify(v) ?? String(v)}`);
  return n;
}

/** `v` rounded to 10 decimals, so 0.1 * 3 reads as 0.3 and -0 as 0. */
export function tidy(v: number): number {
  const r = Number(v.toFixed(10));
  return Object.is(r, -0) ? 0 : r;
}

/** A number as text: at most `places` decimals, no trailing zeros, a true minus sign. */
export function fmt(v: number, places = 3): string {
  const s = String(Number(tidy(v).toFixed(places)));
  return s === "-0" ? "0" : s.replace("-", "−");
}

function gcd(a: number, b: number): number {
  a = Math.abs(a); b = Math.abs(b);
  while (b) [a, b] = [b, a % b];
  return a;
}

/** `n / d` in lowest terms as text: "3/4", "−1/2", "2" (whole numbers stay whole). */
export function fraction(n: number, d: number): string {
  const g = gcd(n, d) || 1;
  const [p, q] = [n / g, d / g];
  const sign = p * q < 0 ? "−" : "";
  return Math.abs(q) === 1 ? `${sign}${Math.abs(p)}` : `${sign}${Math.abs(p)}/${Math.abs(q)}`;
}

/** √n in simplest form ("2√2", "√34", "5") when n is a whole number, else null. */
export function surd(n: number): string | null {
  const r = Math.round(n);
  if (Math.abs(n - r) > 1e-9 || r < 0) return null;
  let outside = 1;
  let inside = r;
  for (let k = 2; k * k <= inside; k++) {
    while (inside % (k * k) === 0) { inside /= k * k; outside *= k; }
  }
  if (inside === 1) return String(outside);
  return `${outside === 1 ? "" : outside}√${inside}`;
}

/** A length as text: exact when it can be ("5", "3√5 ≈ 6.71"), else rounded ("≈ 6.71") when `approx`. */
export function lengthText(v: number, square: number | null, approx: boolean): string {
  if (square !== null) {
    const s = surd(square);
    if (s !== null) return s.includes("√") ? `${s} ≈ ${fmt(v, 2)}` : s;
  }
  const exact = Math.abs(v - Number(v.toFixed(3))) < 1e-9;
  return exact && !approx ? fmt(v) : `≈ ${fmt(v, 2)}`;
}

/** A dashed polyline. */
export function dashed(c: CanvasRenderingContext2D, pts: Pt[], color: string, width: number, dash: [number, number] = [10, 8]): void {
  c.save();
  c.setLineDash(dash);
  line(c, pts, color, width);
  c.restore();
}

/** A filled dot, ringed in `stroke` when given (an open dot is paper ringed in colour). */
export function dot(c: CanvasRenderingContext2D, p: Pt, rad: number, fill: string, stroke?: string, width = 3): void {
  c.beginPath();
  c.arc(p[0], p[1], rad, 0, Math.PI * 2);
  c.fillStyle = fill;
  c.fill();
  if (stroke) {
    c.strokeStyle = stroke;
    c.lineWidth = width;
    c.stroke();
  }
}

/** The convex hull of `pts` (monotone chain), counter-clockwise. */
export function convexHull(pts: Pt[]): Pt[] {
  const p = [...pts].sort((a, b) => a[0] - b[0] || a[1] - b[1]);
  if (p.length < 3) return p;
  const cross = (o: Pt, a: Pt, b: Pt): number => (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);
  const lower: Pt[] = [];
  for (const q of p) {
    while (lower.length >= 2 && cross(lower[lower.length - 2], lower[lower.length - 1], q) <= 0) lower.pop();
    lower.push(q);
  }
  const upper: Pt[] = [];
  for (const q of [...p].reverse()) {
    while (upper.length >= 2 && cross(upper[upper.length - 2], upper[upper.length - 1], q) <= 0) upper.pop();
    upper.push(q);
  }
  return [...lower.slice(0, -1), ...upper.slice(0, -1)];
}

/** Points around a circle, for hulls. */
export function ring(cx: number, cy: number, rad: number, n = 24): Pt[] {
  return Array.from({ length: n }, (_, i): Pt => [cx + rad * Math.cos((i / n) * Math.PI * 2), cy + rad * Math.sin((i / n) * Math.PI * 2)]);
}

/** Moves `t` up (or down, `dir` 1) in steps until it clears every box in `taken`, then adds it to `taken`. */
export function settle(t: TextBox, taken: Rect[], dir: -1 | 1 = -1, gap = 4): TextBox {
  for (let i = 0; i < 40 && taken.some((r) => overlap(r, t.rect, -gap)); i++) t.rect.y += dir * 6;
  taken.push(t.rect);
  return t;
}

/** Moves every text box by (dx, dy). */
export function shift(texts: TextBox[], dx: number, dy: number): void {
  for (const t of texts) { t.rect.x += dx; t.rect.y += dy; }
}

/** Whether `r` lies inside `outer`. */
export const inside = (r: Rect, outer: Rect): boolean =>
  r.x >= outer.x - 0.5 && r.y >= outer.y - 0.5 && r.x + r.w <= outer.x + outer.w + 0.5 && r.y + r.h <= outer.y + outer.h + 0.5;

/** Whether segment pq passes through `r` or within `pad` of it. */
export function segHits(p: Pt, q: Pt, r: Rect, pad = 6): boolean {
  const n = Math.max(8, Math.ceil(Math.hypot(q[0] - p[0], q[1] - p[1]) / 3));
  for (let i = 0; i <= n; i++) {
    const [x, y] = [p[0] + ((q[0] - p[0]) * i) / n, p[1] + ((q[1] - p[1]) * i) / n];
    if (x > r.x - pad && x < r.x + r.w + pad && y > r.y - pad && y < r.y + r.h + pad) return true;
  }
  return false;
}
