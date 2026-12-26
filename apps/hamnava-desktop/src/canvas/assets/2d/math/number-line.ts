// A number line: ticks at a sensible spacing (whole numbers, fractions, decimals, negatives), marked points,
// shaded intervals for inequalities with open and closed ends, and hop arrows for adding and subtracting.
import type { Asset2d } from "../../asset";
import type { AssetCard } from "../../card";
import { type Kit, type Place, type Pt, type Rect, type TextBox, COLORS, PAPER, arrowLine, clamp01, drawLabel, line, paint, partial, ptsRect, union } from "../../../kit";
import { dot, finite, fmt, fraction, options, parseNumber, pick, settle, tidy } from "./shared";

export const card: AssetCard = {
  id: "number-line",
  call: "kit.numberLine",
  mode: "2d",
  kind: "part",
  domain: "math",
  summary: "A number line with auto ticks, marked points, shaded inequalities (open/closed ends) and hops for + and −.",
  aliases: ["number line", "integers", "negative numbers", "inequality", "interval", "fractions on a line", "counting on", "solution set"],
  answers: [
    "how do I show x > 3 on a number line",
    "what is -3 + 5",
    "where does 3/4 go between 0 and 1",
    "what is the difference between an open and a closed circle",
  ],
  anchors: [
    { name: "n0", note: "the tick at 0; every tick has one: n3, n-2, n2_5 for 2.5, n0_75 for 3/4" },
    { name: "shade", note: "the middle of the shaded interval (shade2 for a second one)" },
    { name: "low", note: "the left end of the shaded interval: its open or closed circle" },
    { name: "high", note: "the right end of the shaded interval: its open or closed circle" },
  ],
  params: [
    { name: "from, to", note: "the ends of the line; left out, they fit the points, shading and hops", default: "-5, 5" },
    { name: "step", note: "the gap between ticks, like 1, 0.5, 10; left out, a tidy one is chosen" },
    { name: "denominator", note: "ticks in fractions of 1, labelled as fractions: 4 gives 1/4, 1/2, 3/4", range: [2, 12] },
    { name: "points", note: "up to 8 marked numbers: 2, '3/4', -1.5 or {value, label, color, open}; anchors p1, p2..." },
    { name: "shade", note: "an inequality to shade: 'x >= 2', '-1 < x <= 3', 'x < 0 or x > 4'" },
    { name: "hops", note: "a sum to show as hops: '-3 + 5', '2 - 7', '-1 + (-3)'; anchors hop1, hop2..., begin, result" },
  ],
  facts: "A closed (filled) circle means the end is included (≤, ≥); an open circle means it is not (<, >). An arrow on the shading means it goes on forever. Adding a positive number hops right; subtracting hops left; adding a negative hops left.",
  example: "const n = kit.numberLine({shade: '-1 < x <= 3'}); kit.leader('open circle: −1 is not included', n + '.low')",
};

const KEYS = ["from", "to", "min", "max", "range", "step", "denominator", "fractions", "points", "point", "shade", "inequality", "interval", "hops", "sum", "label"];
const LIKE = "{from: -5, to: 5, points: [2], shade: 'x >= 2', hops: '-3 + 5'}";
const POINT_COLORS = ["red", "blue", "green", "purple", "gold", "copper"] as const;
const NICE = [1, 2, 5];

/** The smallest 1, 2 or 5 × 10^k step that splits `span` into at most `target` gaps. */
export function niceStep(span: number, target = 10): number {
  const raw = span / Math.max(1, target);
  let p = 10 ** Math.floor(Math.log10(raw));
  for (let guard = 0; guard < 40; guard++, p *= 10) {
    for (const m of NICE) {
      const s = tidy(m * p);
      if (s >= raw * (1 - 1e-9)) return s;
    }
  }
  return 1;
}

/** The coarsest grain (1, 0.5, 0.25, 0.1...) every value sits on, so whole-number sums get whole-number ticks. */
export function grain(values: number[]): number {
  for (const g of [1, 0.5, 0.25, 0.2, 0.1, 0.05, 0.02, 0.01]) {
    if (values.every((v) => Math.abs(v / g - Math.round(v / g)) < 1e-7)) return g;
  }
  return 0;
}

/** Every multiple of `step` from `from` to `to`, tidied so 0.1 * 3 is 0.3. */
export function ticks(from: number, to: number, step: number): number[] {
  const out: number[] = [];
  for (let k = Math.ceil(tidy(from / step)); k <= Math.floor(tidy(to / step)); k++) out.push(tidy(k * step));
  return out;
}

/** How many decimals `step` needs (0.25 needs 2, 5 needs 0). */
export function decimalsOf(step: number): number {
  for (let d = 0; d <= 6; d++) if (Math.abs(step * 10 ** d - Math.round(step * 10 ** d)) < 1e-7) return d;
  return 6;
}

/** A tick's label: a fraction in lowest terms over `den`, or a decimal with the step's places. */
export function tickLabel(v: number, step: number, den?: number): string {
  if (den) return fraction(Math.round(v * den), den);
  return fmt(v, decimalsOf(step));
}

/** The anchor name for the tick at `v`: n3, n-2, n2_5, n0_75. */
export function tickAnchor(v: number): string {
  return `n${String(tidy(Number(v.toFixed(6)))).replace(".", "_")}`;
}

/** One stretch of the line: where it starts and ends (±Infinity for a ray) and whether each end is included. */
export interface Interval { lo: number; hi: number; loClosed: boolean; hiClosed: boolean; text: string }

const NUM = String.raw`-?\d+(?:\.\d+)?(?:\s*\/\s*\d+)?`;
const VAR = String.raw`[a-zA-Zθ][a-zA-Z0-9]*`;
const OP = "<=|>=|<|>|=";

/** The inequality as one or two intervals: 'x >= 2', '-1 < x <= 3', 'x < 0 or x > 4', 'x > -1 and x < 3'. */
export function parseInequality(s: string): Interval[] {
  const text = String(s).replace(/≥|=>/g, ">=").replace(/≤|=</g, "<=").replace(/[−–]/g, "-").trim();
  const parts = text.split(/\s+or\s+|\|\||∪/i).map((p) => p.trim()).filter(Boolean);
  if (parts.length === 0 || parts.length > 2) throw new Error(`shade takes one inequality, or two joined by "or", like 'x >= 2' or 'x < 0 or x > 4'; got "${s}"`);
  return parts.map((part) => {
    const iv = { lo: -Infinity, hi: Infinity, loClosed: false, hiClosed: false };
    const lower = (n: number, closed: boolean): void => {
      if (n > iv.lo || (n === iv.lo && !closed)) { iv.lo = n; iv.loClosed = closed; }
    };
    const upper = (n: number, closed: boolean): void => {
      if (n < iv.hi || (n === iv.hi && !closed)) { iv.hi = n; iv.hiClosed = closed; }
    };
    // x op n, read the way it is written; n op x is the same with the sides swapped.
    const apply = (op: string, n: number, varOnLeft: boolean): void => {
      const flip: Record<string, string> = { "<": ">", ">": "<", "<=": ">=", ">=": "<=", "=": "=" };
      const o = varOnLeft ? op : flip[op];
      if (o === ">" || o === ">=") lower(n, o === ">=");
      else if (o === "<" || o === "<=") upper(n, o === "<=");
      else { lower(n, true); upper(n, true); }
    };
    let name = "";
    for (const clause of part.split(/\s+and\s+|&&|,|∩/i).map((c) => c.trim()).filter(Boolean)) {
      const both = new RegExp(`^(${NUM})\\s*(${OP})\\s*(${VAR})\\s*(${OP})\\s*(${NUM})$`).exec(clause);
      const right = new RegExp(`^(${VAR})\\s*(${OP})\\s*(${NUM})$`).exec(clause);
      const left = new RegExp(`^(${NUM})\\s*(${OP})\\s*(${VAR})$`).exec(clause);
      if (both) {
        apply(both[2], parseNumber(both[1]), false);
        apply(both[4], parseNumber(both[5]), true);
        name = both[3];
      } else if (right) {
        apply(right[2], parseNumber(right[3]), true);
        name = right[1];
      } else if (left) {
        apply(left[2], parseNumber(left[1]), false);
        name = left[3];
      } else {
        throw new Error(`cannot read the inequality "${clause}": write it like 'x >= 2', '-1 < x <= 3' or 'x < 0 or x > 4'`);
      }
    }
    if (iv.lo > iv.hi || (iv.lo === iv.hi && !(iv.loClosed && iv.hiClosed))) {
      throw new Error(`no number fits "${part}": the smaller number goes on the left, like '-1 < x <= 3'`);
    }
    return { ...iv, text: intervalText(iv, name || "x") };
  });
}

/** An interval written as an inequality: "x ≥ 2", "−1 < x ≤ 3". */
function intervalText(iv: Omit<Interval, "text">, v: string): string {
  const lo = `${fmt(iv.lo)} ${iv.loClosed ? "≤" : "<"} `;
  const hi = ` ${iv.hiClosed ? "≤" : "<"} ${fmt(iv.hi)}`;
  if (iv.lo === iv.hi) return `${v} = ${fmt(iv.lo)}`;
  if (iv.lo === -Infinity) return `${v}${iv.hiClosed ? " ≤ " : " < "}${fmt(iv.hi)}`;
  if (iv.hi === Infinity) return `${v}${iv.loClosed ? " ≥ " : " > "}${fmt(iv.lo)}`;
  return `${lo}${v}${hi}`;
}

function readShade(v: unknown): Interval[] {
  if (v === undefined || v === null || v === false) return [];
  if (typeof v === "string") return parseInequality(v);
  if (Array.isArray(v)) {
    if (v.length > 2) throw new Error("shade takes at most two intervals, like 'x < 0 or x > 4'");
    return v.flatMap((x) => readShade(x));
  }
  if (typeof v === "object") {
    const o = v as Record<string, unknown>;
    const loRaw = pick(o, "from", "min", "lo");
    const hiRaw = pick(o, "to", "max", "hi");
    const lo = loRaw === undefined ? -Infinity : finite(loRaw, "shade.from", "-1");
    const hi = hiRaw === undefined ? Infinity : finite(hiRaw, "shade.to", "3");
    const closed = o.closed ?? true;
    const [lc, hc] = Array.isArray(closed) ? closed.map(Boolean) : [Boolean(closed), Boolean(closed)];
    if (!(lo <= hi)) throw new Error("shade's from must be smaller than its to");
    const iv = { lo, hi, loClosed: lc && lo !== -Infinity, hiClosed: hc && hi !== Infinity };
    return [{ ...iv, text: intervalText(iv, "x") }];
  }
  throw new Error("shade is an inequality like 'x >= 2' or '-1 < x <= 3'");
}

/** One hop of a sum: where it leaves, where it lands, and what it says ("+5", "+ (−2)"). */
export interface Hop { from: number; to: number; text: string }

/** A sum like "-3 + 5 - 2" or "-1 + (-3)" as its start and hops. */
export function parseHops(v: unknown): { start: number; hops: Hop[] } | null {
  if (v === undefined || v === null || v === false) return null;
  let start: number;
  const steps: { n: number; text: string }[] = [];
  if (typeof v === "string") {
    let s = v.replace(/[−–]/g, "-").replace(/=.*$/, "").trim();
    const first = new RegExp(`^\\(?\\s*(${NUM})\\s*\\)?`).exec(s);
    if (!first) throw new Error(`cannot read the sum "${v}": write it like '-3 + 5' or '2 - 7 + 1'`);
    start = parseNumber(first[1]);
    s = s.slice(first[0].length).trim();
    while (s) {
      const m = new RegExp(`^([+-])\\s*(?:\\(\\s*(${NUM})\\s*\\)|(${NUM}))`).exec(s);
      if (!m) throw new Error(`cannot read "${s}" in the sum "${v}": each step is + or − a number, like '-3 + 5 - (-2)'`);
      const inner = parseNumber(m[2] ?? m[3]);
      const sign = m[1] === "+" ? 1 : -1;
      const shown = m[2] !== undefined ? `(${fmt(inner)})` : fmt(inner);
      steps.push({ n: sign * inner, text: `${m[1] === "+" ? "+" : "−"}${m[2] !== undefined ? " " : ""}${shown}` });
      s = s.slice(m[0].length).trim();
    }
  } else if (Array.isArray(v) || (typeof v === "object")) {
    const o = (Array.isArray(v) ? { start: v[0], steps: v.slice(1) } : v) as Record<string, unknown>;
    start = finite(pick(o, "start", "from"), "hops.start", "-3");
    const raw = pick(o, "steps", "add", "by");
    for (const x of Array.isArray(raw) ? raw : raw === undefined ? [] : [raw]) {
      const n = finite(x, "each hop", "5 or -2");
      steps.push({ n, text: n < 0 ? `− ${fmt(-n)}` : `+ ${fmt(n)}` });
    }
  } else {
    throw new Error("hops is a sum like '-3 + 5' or '2 - 7'");
  }
  if (steps.length === 0) throw new Error(`the sum needs at least one + or − step, like '-3 + 5'`);
  if (steps.length > 6) throw new Error("hops shows at most 6 steps: split a longer sum");
  if (steps.some((st) => st.n === 0)) throw new Error("a hop of 0 goes nowhere: leave it out");
  const hops: Hop[] = [];
  let at = start;
  for (const st of steps) {
    const to = tidy(at + st.n);
    hops.push({ from: at, to, text: st.text.replace(/^([+−])(?=\d)/, "$1") });
    at = to;
  }
  return { start, hops };
}

interface Mark { value: number; label?: string; color: string; open: boolean }

function readPoints(v: unknown): Mark[] {
  if (v === undefined || v === null) return [];
  const list = Array.isArray(v) ? v : [v];
  if (list.length > 8) throw new Error("points takes at most 8 numbers");
  return list.map((p, i) => {
    const color = POINT_COLORS[i % POINT_COLORS.length];
    if (p && typeof p === "object") {
      const o = p as Record<string, unknown>;
      return {
        value: finite(pick(o, "value", "at", "x", "n"), "each point's value", "{value: 2, label: 'A'}"),
        label: typeof o.label === "string" ? o.label : undefined,
        color: paint(typeof o.color === "string" ? o.color : undefined, color),
        open: Boolean(o.open),
      };
    }
    return { value: finite(p, "each point", "2, '3/4' or {value: 2, label: 'A'}"), color: COLORS[color], open: false };
  });
}

/** The line's range, step and fraction denominator from what the call asked for and what it must show. */
export function plan(o: { from?: number; to?: number; step?: number; den?: number }, values: number[], rays: { left: boolean; right: boolean }):
  { from: number; to: number; step: number; den?: number } {
  const den = o.den;
  const fixed = o.from !== undefined && o.to !== undefined;
  let lo = o.from ?? Math.min(...values, ...(values.length ? [] : [den ? 0 : -5]));
  let hi = o.to ?? Math.max(...values, ...(values.length ? [] : [den ? 1 : 5]));
  if (!fixed && values.length) {
    // Bring in 0 when it is close: it is the line's landmark.
    if (Math.min(Math.abs(lo), Math.abs(hi), lo <= 0 && hi >= 0 ? 0 : Infinity) <= Math.max(hi - lo, 5)) { lo = Math.min(lo, 0); hi = Math.max(hi, 0); }
    if (hi - lo < (den ? 1 : 4)) { const mid = (lo + hi) / 2; [lo, hi] = den ? [Math.floor(mid), Math.floor(mid) + 1] : [mid - 2, mid + 2]; }
    lo = o.from ?? lo;
    hi = o.to ?? hi;
  }
  if (!(hi > lo)) throw new Error(`the line needs from < to; got from ${fmt(lo)}, to ${fmt(hi)}`);
  const step = o.step ?? (den ? 1 / den : Math.max(niceStep(hi - lo, 10), grain(values)));
  // A step of room past the outermost number it must show, and more where shading runs on forever.
  if (!fixed && values.length) {
    if (den) {
      lo = o.from ?? Math.floor(tidy(lo)) - (rays.left ? 1 : 0);
      hi = o.to ?? Math.ceil(tidy(hi)) + (rays.right ? 1 : 0);
    } else {
      lo = o.from ?? (Math.ceil(tidy(lo / step)) - 1 - (rays.left ? 2 : 0)) * step;
      hi = o.to ?? (Math.floor(tidy(hi / step)) + 1 + (rays.right ? 2 : 0)) * step;
    }
  }
  return { from: tidy(lo), to: tidy(hi), step, den };
}

export function numberLine(kit: Kit, a: unknown = {}, b?: unknown, c?: unknown): string {
  // numberLine(-5, 5, {...}) reads as from and to.
  let raw: unknown = a;
  if (typeof a === "number" && typeof b === "number") raw = { ...(c && typeof c === "object" ? c : {}), from: a, to: b };
  const o = options(raw, "kit.numberLine", KEYS, LIKE) as Place & Record<string, unknown>;
  const range = Array.isArray(o.range) ? o.range : undefined;
  const fromRaw = pick(o, "from", "min") ?? range?.[0];
  const toRaw = pick(o, "to", "max") ?? range?.[1];
  const from = fromRaw === undefined ? undefined : finite(fromRaw, "from", "-5");
  const to = toRaw === undefined ? undefined : finite(toRaw, "to", "5");
  let den: number | undefined;
  const denRaw = pick(o, "denominator", "fractions");
  if (denRaw !== undefined && denRaw !== false) {
    den = Math.round(denRaw === true ? 4 : finite(denRaw, "denominator", "4"));
    den = Math.min(12, Math.max(2, den));
  }
  let step: number | undefined;
  if (o.step !== undefined) {
    step = finite(o.step, "step", "1 or 0.5");
    if (!(step > 0)) throw new Error("step must be more than 0, like 1 or 0.5");
  }
  const points = readPoints(pick(o, "points", "point"));
  const shades = readShade(pick(o, "shade", "inequality", "interval"));
  const sum = parseHops(pick(o, "hops", "sum"));
  // Fractions given as points ("3/4") with no denominator: use theirs when it is small.
  if (den === undefined && step === undefined) {
    const raws = (Array.isArray(o.points) ? o.points : o.points === undefined ? [] : [o.points]).filter((p): p is string => typeof p === "string");
    const dens = raws.map((s) => /\/\s*(\d+)\s*$/.exec(s)?.[1]).filter(Boolean).map(Number);
    if (dens.length > 0) {
      const lcm = dens.reduce((x, y) => { let [p, q] = [x, y]; while (q) [p, q] = [q, p % q]; return (x * y) / p; }, 1);
      if (lcm <= 12) den = lcm;
    }
  }
  const values = [
    ...points.map((p) => p.value),
    ...shades.flatMap((s) => [s.lo, s.hi].filter(Number.isFinite)),
    ...(sum ? [sum.start, ...sum.hops.map((h) => h.to)] : []),
  ];
  const rays = { left: shades.some((s) => s.lo === -Infinity), right: shades.some((s) => s.hi === Infinity) };
  const pl = plan({ from, to, step, den }, values, rays);
  const n = (pl.to - pl.from) / pl.step;
  if (n > 400) throw new Error(`a step of ${fmt(pl.step)} from ${fmt(pl.from)} to ${fmt(pl.to)} makes ${Math.round(n)} ticks: use a bigger step or a shorter range`);
  if (n < 1) throw new Error(`a step of ${fmt(pl.step)} is longer than the line from ${fmt(pl.from)} to ${fmt(pl.to)}: use a smaller step`);
  for (const v of values) {
    if (v < pl.from - 1e-9 || v > pl.to + 1e-9) throw new Error(`${fmt(v)} is off the line from ${fmt(pl.from)} to ${fmt(pl.to)}: widen from and to, or leave them out`);
  }
  const shadeColor = paint(o.color, "blue");
  const ts = ticks(pl.from, pl.to, pl.step);

  return kit.add("numberLine", [raw], o, 1.4, (r) => {
    const m = kit.measure;
    const pad = 40;
    const [x0, x1] = [r.x + pad + 8, r.x + r.w - pad - 8];
    const X = (v: number): number => x0 + ((v - pl.from) / (pl.to - pl.from)) * (x1 - x0);
    const gap = (x1 - x0) / n;
    if (gap < 5) throw new Error(`the ticks would be ${gap.toFixed(1)} px apart: use a bigger step or a wider slot`);

    // Which ticks get numbers: every one when they fit, else every 2nd, 5th... (halves and wholes for fractions).
    const size = 22;
    const widest = Math.max(...ts.map((v) => kit.text(m, tickLabel(v, pl.step, pl.den), 0, 0, { size, weight: 600 }).rect.w));
    const strides = pl.den ? [...[1, 2, 3, 4, 6].filter((d) => pl.den !== undefined && pl.den % d === 0), pl.den, 2 * pl.den, 5 * pl.den, 10 * pl.den] : [1, 2, 5, 10, 20, 50, 100];
    const stride = strides.find((s) => s * gap >= widest + 14) ?? strides[strides.length - 1];
    const labelled = (v: number): boolean => Math.round(tidy(v / pl.step)) % stride === 0;

    // Room above the line for hops (their arcs and steps), the inequality and point labels; below for numbers.
    const maxArc = Math.max(28, Math.min(130, r.h * 0.42 - 44));
    const arcs = (sum?.hops ?? []).map((h, i, all) => {
      const level = all.slice(0, i).filter((p) => Math.min(p.from, p.to) < Math.max(h.from, h.to) && Math.max(p.from, p.to) > Math.min(h.from, h.to)).length;
      const len = Math.abs(X(h.to) - X(h.from));
      return { h, height: Math.min(maxArc, Math.max(26, len * 0.32)) * (1 + 0.45 * level) };
    });
    const above = Math.max(points.some((p) => p.label !== undefined || !ts.includes(p.value)) ? 56 : 20, shades.length ? 62 : 0, ...arcs.map((a) => a.height + 54));
    const below = sum && points.length ? 92 : 50;
    const y = r.y + (r.h - above - below) / 2 + above;

    const texts: TextBox[] = [];
    const taken: Rect[] = [];
    const anchors: Record<string, Pt> = {};
    const tickMarks: { v: number; major: boolean }[] = [];
    for (const v of ts) {
      const major = labelled(v);
      tickMarks.push({ v, major });
      anchors[tickAnchor(v)] = [X(v), y];
      if (major) {
        const t = kit.text(m, tickLabel(v, pl.step, pl.den), X(v), y + 30, { size, weight: Number.isInteger(tidy(v)) ? 700 : 600, color: COLORS.ink });
        texts.push(t);
        taken.push(t.rect);
      }
    }

    // Shading: a thick band in colour, an open or closed circle at each end, an arrow where it runs on forever.
    const lineEnds: [number, number] = [r.x + 14, r.x + r.w - 14];
    const bands = shades.map((s, i) => {
      const a = s.lo === -Infinity ? lineEnds[0] : X(s.lo);
      const z = s.hi === Infinity ? lineEnds[1] : X(s.hi);
      const mid = s.lo === -Infinity && s.hi !== Infinity ? (X(s.hi) + Math.max(a, X(pl.from))) / 2
        : s.hi === Infinity && s.lo !== -Infinity ? (X(s.lo) + Math.min(z, X(pl.to))) / 2 : (a + z) / 2;
      const t = settle(kit.text(m, s.text, mid, y - 38, { size: 28, weight: 700, color: shadeColor }), taken);
      texts.push(t);
      anchors[i === 0 ? "shade" : `shade${i + 1}`] = [mid, y];
      if (i === 0 && s.lo !== -Infinity) anchors.low = [X(s.lo), y];
      if (i === 0 && s.hi !== Infinity) anchors.high = [X(s.hi), y];
      if (i === 1 && s.lo !== -Infinity) anchors.low2 = [X(s.lo), y];
      if (i === 1 && s.hi !== Infinity) anchors.high2 = [X(s.hi), y];
      return { s, a, z };
    });

    // Points: a dot on the line, its label above when it has one (or when its number has no tick label).
    const dots = points.map((p, i) => {
      const at: Pt = [X(p.value), y];
      anchors[`p${i + 1}`] = at;
      const shown = p.label ?? (ts.some((v) => Math.abs(v - p.value) < 1e-9 && labelled(v)) ? undefined : fmt(p.value));
      if (shown !== undefined) texts.push(settle(kit.text(m, shown, at[0], sum ? y + 66 : y - 32, { size: 26, weight: 700, color: p.color }), taken, sum ? 1 : -1));
      return { p, at };
    });

    // Hops: an arc over the line for each step of the sum, its step written over the top.
    const hopArcs = arcs.map(({ h, height }, i) => {
      const [xa, xb] = [X(h.from), X(h.to)];
      const pts: Pt[] = Array.from({ length: 33 }, (_, k): Pt => {
        const u = k / 32;
        return [xa + (xb - xa) * u, y - height * Math.sin(Math.PI * u)];
      });
      const color = h.to > h.from ? COLORS.green : COLORS.red;
      const top: Pt = [(xa + xb) / 2, y - height];
      anchors[`hop${i + 1}`] = top;
      texts.push(settle(kit.text(m, h.text, top[0], top[1] - 26, { size: 26, weight: 700, color }), taken));
      return { pts, color };
    });
    if (sum) {
      anchors.begin = [X(sum.start), y];
      anchors.result = [X(sum.hops[sum.hops.length - 1].to), y];
    }

    const shapeTop = Math.min(y - 12, ...hopArcs.flatMap((a) => a.pts.map((p) => p[1])));
    // An open diagram: notes may sit in its empty space, clear of the line, its ticks and the hop arcs.
    const strokes: Pt[][] = [
      [[lineEnds[0], y], [lineEnds[1], y]],
      ...tickMarks.map((tk): Pt[] => [[X(tk.v), y - 11], [X(tk.v), y + 11]]),
      ...hopArcs.map((h) => h.pts),
    ];
    const bounds = union([ptsRect([[lineEnds[0], shapeTop], [lineEnds[1], y + 14]]), ...texts.map((t) => t.rect)]);

    return {
      bounds, texts, strokes, anchors,
      draw: (cx, p) => {
        const show = (a: number, b: number): number => clamp01((p - a) / (b - a));
        const lineP = show(0, 0.35);
        // The line runs on both ways: arrow heads at both ends.
        const mid = (lineEnds[0] + lineEnds[1]) / 2;
        arrowLine(cx, partial([[mid, y], [lineEnds[1], y]], lineP), COLORS.ink, 3, 14);
        arrowLine(cx, partial([[mid, y], [lineEnds[0], y]], lineP), COLORS.ink, 3, 14);
        cx.globalAlpha = show(0.2, 0.45);
        for (const tk of tickMarks) line(cx, [[X(tk.v), y - (tk.major ? 11 : 7)], [X(tk.v), y + (tk.major ? 11 : 7)]], COLORS.ink, tk.major ? 2.5 : 2);
        for (const t of texts.slice(0, tickMarks.filter((tk) => tk.major).length)) drawLabel(cx, t, cx.globalAlpha);
        cx.globalAlpha = 1;
        const rest = texts.slice(tickMarks.filter((tk) => tk.major).length);
        const sp = show(0.4, 0.8);
        for (const { s, a, z } of bands) {
          const seg = partial([[a, y], [z, y]], sp);
          if (s.hi === Infinity && sp >= 0.999) arrowLine(cx, seg, shadeColor, 8, 20);
          else if (s.lo === -Infinity && sp >= 0.999) arrowLine(cx, [...seg].reverse(), shadeColor, 8, 20);
          else line(cx, seg, shadeColor, 8);
          if (sp > 0.95) {
            if (s.lo !== -Infinity) dot(cx, [X(s.lo), y], 10, s.loClosed ? shadeColor : PAPER, shadeColor, 3.5);
            if (s.hi !== Infinity) dot(cx, [X(s.hi), y], 10, s.hiClosed ? shadeColor : PAPER, shadeColor, 3.5);
          }
        }
        const dp = show(0.45, 0.6);
        if (dp > 0) for (const { p: pt, at } of dots) dot(cx, at, 9 * dp, pt.open ? PAPER : pt.color, pt.color, 3);
        if (sum) {
          const hp = show(0.45, 1);
          dot(cx, [X(sum.start), y], 8, COLORS.ink);
          hopArcs.forEach((h, i) => {
            const k = clamp01(hp * hopArcs.length - i);
            if (k > 0) arrowLine(cx, partial(h.pts, k), h.color, 3.5, 14);
            if (k >= 1 && i === hopArcs.length - 1) dot(cx, [X(sum.hops[i].to), y], 9, PAPER, COLORS.ink, 3.5);
          });
        }
        for (const t of rest) drawLabel(cx, t, show(0.5, 0.9));
      },
    };
  }, "full");
}

export const asset: Asset2d = {
  card,
  build: numberLine,
  gallery: [
    "kit.numberLine({hops: '-3 + 5'})",
    "kit.numberLine({hops: '2 - 7 + (-1)', points: [{value: -6, label: 'answer'}]})",
    "kit.numberLine({denominator: 4, points: ['3/4', {value: '1/4', label: 'A'}]})",
    "kit.numberLine({shade: 'x < -2 or x >= 3', slot: 'top-left'})",
    "const n = kit.numberLine({from: 0, to: 1, step: 0.1, points: [0.35, 0.8]}); kit.leader('0.35 sits between 0.3 and 0.4', n + '.p1'); kit.leader('0.8', n + '.p2', {side: 'below'})",
  ],
};
