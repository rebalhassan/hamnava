// Lays a netlist out as a schematic: the source on the left side of a rectangular loop (+ at the top), the rest
// of the loop clockwise along the top, right and bottom sides, so conventional current runs clockwise. A parallel
// group stacks its branches into the loop; a voltmeter bridges its part on the outside. Every wire is horizontal
// or vertical, branches meet at junction dots, and nothing crosses, because each piece owns its own band.
import { type Pt, type Rect, type TextBox, ptsRect, union } from "../../../kit";
import { type Entry, type Group, type Meter, type Netlist, type Part, blocks } from "./netlist";
import { type Shape, GROUND, shape } from "./symbols";

export type TextFn = (s: string, x: number, cy: number, o: { size: number; weight: number }) => TextBox;

export interface Body {
  id: string;
  part: Part;
  shape: Shape;
  /** Where u = 0, v = 0 of the symbol's frame lands, and its direction along and off the wire. */
  P: (u: number, v: number) => Pt;
  rect: Rect;
  terminals: [Pt, Pt];
  /** A voltmeter across something, not a part of the loop. */
  meter: boolean;
}
export interface Run { pts: Pt[]; on: boolean }
export interface Geo {
  wires: [Pt, Pt][];
  dots: Pt[];
  bodies: Body[];
  /** Values beside parts and meter letters. */
  texts: TextBox[];
  anchors: Record<string, Pt>;
  /** The paths current takes, in its direction, and whether it flows there. */
  runs: Run[];
  /** Stretches of wire with no current, though their run has some (a blocked first branch). */
  still: Rect[];
  ground: Pt | null;
  bounds: Rect;
  k: number;
  /** The loop's own rectangle. */
  loop: Rect;
}

interface Frame { o: Pt; d: Pt; n: Pt; horiz: boolean }
// Snapped to a thousandth, so one point reached two ways is the same point.
const snap = (x: number): number => Math.round(x * 1000) / 1000;
const at = (f: Frame, u: number, v: number): Pt => [snap(f.o[0] + u * f.d[0] + v * f.n[0]), snap(f.o[1] + u * f.d[1] + v * f.n[1])];

/** One stretch of wire along a frame at offset v, cut where bodies sit and split at junctions and taps. */
interface Rail { f: Frame; v: number; from: number; to: number; cuts: [number, number][]; breaks: number[] }
function emit(r: Rail, out: [Pt, Pt][]): void {
  const us = [...new Set([r.from, r.to, ...r.cuts.flat(), ...r.breaks.filter((u) => u > r.from && u < r.to)])].sort((a, b) => a - b);
  for (let i = 1; i < us.length; i++) {
    const [a, b] = [us[i - 1], us[i]];
    if (b - a < 0.01) continue;
    const mid = (a + b) / 2;
    if (r.cuts.some(([x, y]) => mid > x && mid < y)) continue;
    out.push([at(r.f, a, r.v), at(r.f, b, r.v)]);
  }
}

interface Ctx {
  n: Netlist; k: number; text: TextFn; on: Set<string>; geo: Geo;
  size: number; letter: number;
  meterOf: Map<string, Meter>;
  groupNo: Map<string, number>;
}
interface Block {
  len: number; out: number; inn: number;
  place(f: Frame, u0: number, main: Rail): void;
}

const dims = (c: Ctx, s: string, horiz: boolean): { along: number; perp: number } => {
  const t = c.text(s, 0, 0, { size: c.size, weight: 600 });
  return horiz ? { along: t.rect.w, perp: t.rect.h } : { along: t.rect.h, perp: t.rect.w };
};

/** The space a voltmeter takes beyond what it measures, and the shortest span its two leads may have. */
function meterBand(c: Ctx, m: Meter, horiz: boolean): { band: number; span: number } {
  const R = 21 * c.k;
  const lab = m.text ? dims(c, m.text, horiz) : null;
  return { band: 14 * c.k + 2 * R + (lab ? 8 * c.k + lab.perp : 0), span: Math.max(2 * R + 28 * c.k, lab ? lab.along + 12 * c.k : 0) };
}

/** Puts a voltmeter across the stretch ua..ub of a rail at offset `rv`, beyond `vb` on the outward side. */
function placeMeter(c: Ctx, f: Frame, rail: Rail, ua: number, ub: number, vb: number, m: Meter): void {
  const { k, geo } = c;
  const R = 21 * k;
  const vr = vb + 14 * k + R;
  const mid = (ua + ub) / 2;
  rail.breaks.push(ua, ub);
  geo.dots.push(at(f, ua, rail.v), at(f, ub, rail.v));
  geo.wires.push([at(f, ua, rail.v), at(f, ua, vr)], [at(f, ub, rail.v), at(f, ub, vr)]);
  emit({ f, v: vr, from: ua, to: ub, cuts: [[mid - R, mid + R]], breaks: [] }, geo.wires);
  const part: Part = { id: m.id, type: "voltmeter", text: m.text, closed: false, reverse: false, cells: 1 };
  body(c, f, part, mid - R, vr, true);
  if (m.text) label(c, f, mid, vr + R, m.text);
  geo.anchors[m.id] = at(f, mid, vr);
}

function body(c: Ctx, f: Frame, p: Part, ub: number, rv: number, meter = false): Shape {
  const sh = shape(p, c.k);
  const P = (u: number, v: number): Pt => at(f, ub + u, rv + v);
  const rect = ptsRect([P(0, -sh.inn), P(sh.len, -sh.inn), P(0, sh.out), P(sh.len, sh.out)]);
  c.geo.bodies.push({ id: p.id, part: p, shape: sh, P, rect, terminals: [P(0, 0), P(sh.len, 0)], meter });
  if (sh.letter) {
    const [x, y] = P(sh.len / 2, 0);
    c.geo.texts.push(c.text(sh.letter, x, y, { size: c.letter, weight: 700 }));
  }
  if (!meter) c.geo.anchors[p.id] = P(sh.len / 2, 0);
  return sh;
}

/** A part's value beside it: centred on `uc`, beyond `ext` on the side of `ext`'s sign. */
function label(c: Ctx, f: Frame, uc: number, ext: number, s: string): void {
  const side = ext < 0 ? -1 : 1;
  const { perp } = dims(c, s, f.horiz);
  const [x, y] = at(f, uc, ext + side * (8 * c.k + perp / 2));
  c.geo.texts.push(c.text(s, x, y, { size: c.size, weight: 600 }));
}

/** A part on a rail. `side` is where its value goes: +1 outward, -1 inward. */
function partBlock(c: Ctx, p: Part, horiz: boolean, side: 1 | -1, pad: number): Block {
  const sh = shape(p, c.k);
  const lab = p.text ? dims(c, p.text, horiz) : null;
  const meter = c.meterOf.get(p.id);
  const mb = meter ? meterBand(c, meter, horiz) : null;
  const tap = pad * 0.3;
  let len = sh.len + 2 * pad;
  if (lab) len = Math.max(len, lab.along + 2 * pad * 0.6);
  if (mb) len = Math.max(len, mb.span + 2 * tap);
  const labOut = lab && side > 0 ? 8 * c.k + lab.perp : 0;
  const labIn = lab && side < 0 ? 8 * c.k + lab.perp : 0;
  const outBase = sh.out + labOut;
  return {
    len, out: outBase + (mb ? mb.band : 0), inn: sh.inn + labIn,
    place(f, u0, rail) {
      const ub = u0 + (len - sh.len) / 2;
      rail.cuts.push([ub, ub + sh.len]);
      body(c, f, p, ub, rail.v);
      if (p.text) label(c, f, ub + sh.len / 2, side > 0 ? rail.v + sh.out : rail.v - sh.inn, p.text);
      if (meter) placeMeter(c, f, rail, u0 + tap, u0 + len - tap, rail.v + outBase, meter);
    },
  };
}

function groupBlock(c: Ctx, g: Group, horiz: boolean, pad: number): Block {
  const { k } = c;
  const J = 26 * k;
  const edge = 6 * k;
  const branches = g.branches.map((b, i) => b.map((p) => partBlock(c, p, horiz, i === 0 ? 1 : -1, 16 * k)));
  const inner = Math.max(...branches.map((b) => b.reduce((s, x) => s + x.len, 0)));
  const meter = c.meterOf.get(`group:${g.id}`);
  const mb = meter ? meterBand(c, meter, horiz) : null;
  const tap = pad * 0.3;
  let len = inner + 2 * J + 2 * edge;
  if (mb) len = Math.max(len, mb.span + 2 * tap);
  const offs = [0];
  for (let i = 1; i < branches.length; i++) {
    const above = Math.max(...branches[i - 1].map((x) => x.inn));
    const below = Math.max(...branches[i].map((x) => x.out));
    offs.push(offs[i - 1] + Math.max(64 * k, above + 26 * k + below));
  }
  const last = branches.length - 1;
  const outBase = Math.max(...branches[0].map((x) => x.out));
  const no = c.groupNo.get(g.id) ?? 1;
  return {
    len, out: outBase + (mb ? mb.band : 0), inn: offs[last] + Math.max(...branches[last].map((x) => x.inn)),
    place(f, u0, rail) {
      const { geo } = c;
      const [uS, uJ] = [u0 + J, u0 + len - J];
      rail.breaks.push(uS, uJ);
      const on = branches.map((_, i) => !g.branches[i].some((p) => blocks(p, c.n.source.type === "ac")) && c.on.size > 0);
      branches.forEach((b, i) => {
        const v = rail.v - offs[i];
        const r: Rail = i === 0 ? rail : { f, v, from: uS, to: uJ, cuts: [], breaks: [] };
        const total = b.reduce((s, x) => s + x.len, 0);
        const gap = (uJ - uS - 2 * edge - total) / (b.length + 1);
        let u = uS + edge + gap;
        for (const x of b) { x.place(f, u, r); u += x.len + gap; }
        if (i > 0) {
          emit(r, geo.wires);
          geo.wires.push([at(f, uS, rail.v - offs[i - 1]), at(f, uS, v)], [at(f, uJ, rail.v - offs[i - 1]), at(f, uJ, v)]);
          const feeds = on.slice(i).some(Boolean);
          geo.runs.push({ pts: [at(f, uS, rail.v - offs[i - 1]), at(f, uS, v)], on: feeds });
          geo.runs.push({ pts: [at(f, uS, v), at(f, uJ, v)], on: on[i] });
          geo.runs.push({ pts: [at(f, uJ, v), at(f, uJ, rail.v - offs[i - 1])], on: feeds });
        } else if (!on[0]) {
          geo.still.push(ptsRect([at(f, uS + 1, rail.v - 3), at(f, uJ - 1, rail.v + 3)]));
        }
        if (i < last) geo.dots.push(at(f, uS, v), at(f, uJ, v));
      });
      geo.anchors[`split${no}`] = at(f, uS, rail.v);
      geo.anchors[`join${no}`] = at(f, uJ, rail.v);
      geo.anchors[g.id] = at(f, (uS + uJ) / 2, rail.v - offs[last] / 2);
      if (meter) placeMeter(c, f, rail, u0 + tap, u0 + len - tap, rail.v + outBase, meter);
    },
  };
}

const blockOf = (c: Ctx, e: Entry, horiz: boolean): Block =>
  ("part" in e ? partBlock(c, e.part, horiz, 1, 22 * c.k) : groupBlock(c, e.group, horiz, 22 * c.k));

type Side = "left" | "top" | "right" | "bottom";
const SIDES: Side[] = ["left", "top", "right", "bottom"];

/** The schematic with the loop entries split over the sides as top = loop[0, a), right = [a, b), bottom = [b, end). */
function attempt(n: Netlist, split: [number, number], k: number, grow: [number, number], origin: Pt, text: TextFn, on: Set<string>, fixed?: [number, number]): Geo {
  const geo: Geo = { wires: [], dots: [], bodies: [], texts: [], anchors: {}, runs: [], still: [], ground: null, bounds: { x: 0, y: 0, w: 0, h: 0 }, k, loop: { x: 0, y: 0, w: 0, h: 0 } };
  const meterOf = new Map(n.meters.map((m) => [m.part ?? `group:${m.group}`, m]));
  const groupNo = new Map(n.loop.flatMap((e) => ("group" in e ? [e.group.id] : [])).map((id, i) => [id, i + 1]));
  const c: Ctx = {
    n, k, text, on, geo, meterOf, groupNo,
    size: Math.round(Math.min(26, Math.max(18, 22 * k))), letter: Math.round(Math.min(30, Math.max(16, 24 * k))),
  };
  const [a, b] = split;
  const lists: Record<Side, Entry[]> = { left: [{ part: n.source }], top: n.loop.slice(0, a), right: n.loop.slice(a, b), bottom: n.loop.slice(b) };
  const blocksOf = (s: Side): Block[] => lists[s].map((e) => blockOf(c, e, s === "top" || s === "bottom"));
  const sides = Object.fromEntries(SIDES.map((s) => [s, blocksOf(s)])) as Record<Side, Block[]>;
  const C = 36 * k;
  const need = (s: Side): number => sides[s].reduce((t, x) => t + x.len, 0) + 2 * C;
  const inn = (s: Side): number => Math.max(0, ...sides[s].map((x) => x.inn));
  let W = Math.max(need("top"), need("bottom"), inn("left") + inn("right") + 40 * k, 150 * k) + grow[0];
  let H = Math.max(need("left"), need("right"), inn("top") + inn("bottom") + 40 * k, 130 * k) + grow[1];
  H = Math.max(H, W * 0.42);
  W = Math.max(W, H * 1.05);

  if (fixed) [W, H] = fixed;
  // Grow the loop until no part reaching inside it meets one from another side.
  for (let tries = 0; !fixed; tries++) {
    const ins: { side: Side; r: Rect }[] = [];
    for (const s of SIDES) {
      const f = frame(s, origin, W, H);
      const L = s === "top" || s === "bottom" ? W : H;
      for (const [u0, x] of spread(sides[s], L, C)) ins.push({ side: s, r: ptsRect([at(f, u0, 0), at(f, u0 + x.len, -x.inn)]) });
    }
    const clash = ins.flatMap((p, i) => ins.slice(i + 1).filter((q) => q.side !== p.side && hits(p.r, q.r, 18 * k)).map((q) => [p.side, q.side]));
    if (clash.length === 0 || tries > 80) break;
    if (clash.some((s) => s.includes("top") && s.includes("bottom"))) H += 12 * k;
    else if (clash.some((s) => s.includes("left") && s.includes("right"))) W += 12 * k;
    else { W += 12 * k; H += 12 * k; }
  }

  geo.loop = { x: origin[0], y: origin[1], w: W, h: H };
  for (const s of SIDES) {
    const f = frame(s, origin, W, H);
    const L = s === "top" || s === "bottom" ? W : H;
    const rail: Rail = { f, v: 0, from: 0, to: L, cuts: [], breaks: [] };
    for (const [u0, x] of spread(sides[s], L, C)) x.place(f, u0, rail);
    if (s === "left") {
      const src = geo.bodies.find((bd) => bd.id === n.source.id) as Body;
      geo.anchors.negative = src.terminals[0];
      geo.anchors.positive = src.terminals[1];
      geo.anchors.source = geo.anchors[n.source.id];
    }
    emit(rail, geo.wires);
  }
  const [x0, y0] = origin;
  const corners: Pt[] = [[x0, y0], [x0 + W, y0], [x0 + W, y0 + H], [x0, y0 + H]];
  geo.runs.unshift({ pts: [geo.anchors.positive, ...corners, geo.anchors.negative], on: on.size > 0 });
  if (n.ground) {
    const g: Pt = [x0, y0 + H];
    geo.ground = g;
    geo.dots.push(g);
    geo.wires.push([g, [g[0], snap(g[1] + 14 * k)]]);
    geo.anchors.ground = [g[0], g[1] + (GROUND.depth - 6) * k];
  }
  const rects = [
    ...geo.wires.map((w) => ptsRect(w)), ...geo.bodies.map((bd) => bd.rect), ...geo.texts.map((t) => t.rect),
    ...(geo.ground ? [{ x: geo.ground[0] - GROUND.half * k, y: geo.ground[1], w: 2 * GROUND.half * k, h: GROUND.depth * k }] : []),
  ];
  geo.bounds = union(rects);
  return geo;
}

function frame(s: Side, o: Pt, W: number, H: number): Frame {
  const [x, y] = o;
  switch (s) {
    case "left": return { o: [x, y + H], d: [0, -1], n: [-1, 0], horiz: false };
    case "top": return { o: [x, y], d: [1, 0], n: [0, -1], horiz: true };
    case "right": return { o: [x + W, y], d: [0, 1], n: [1, 0], horiz: false };
    case "bottom": return { o: [x + W, y + H], d: [-1, 0], n: [0, 1], horiz: true };
  }
}

/** Where each block starts on a side of length L: the spare wire shared out evenly between them. */
function spread(bs: Block[], L: number, C: number): [number, Block][] {
  const total = bs.reduce((s, x) => s + x.len, 0);
  const gap = (L - 2 * C - total) / (bs.length + 1);
  let u = C + gap;
  return bs.map((x) => { const r: [number, Block] = [u, x]; u += x.len + gap; return r; });
}
const hits = (a: Rect, b: Rect, pad: number): boolean =>
  a.x < b.x + b.w + pad && b.x < a.x + a.w + pad && a.y < b.y + b.h + pad && b.y < a.y + a.h + pad;

const MAX_K = 1.35;
const MIN_K = 0.5;

/** The whole schematic laid out to fit `r`, as large as it reasonably goes, centred. Throws when even the
 *  smallest drawing does not fit. */
export function layoutCircuit(n: Netlist, r: Rect, text: TextFn, on: Set<string>): Geo {
  const room = { w: r.w - 16, h: r.h - 12 };
  const E = n.loop.length;
  let best: { split: [number, number]; score: number; f: number } | null = null;
  for (let a = 0; a <= E; a++) {
    for (let b = a; b <= E; b++) {
      const g = attempt(n, [a, b], 1, [0, 0], [0, 0], text, on);
      const f = Math.min(room.w / g.bounds.w, room.h / g.bounds.h);
      const [top, right, bottom] = [a, b - a, E - b];
      // Ties go to a loop read like a textbook's: parts along the top first, the sides balanced.
      const score = f * (1 - 0.05 * Math.abs(top - bottom) - 0.04 * Math.max(0, right - Math.max(top, bottom)) - (top === 0 ? 0.04 : 0));
      if (!best || score > best.score + 1e-9) best = { split: [a, b], score, f };
    }
  }
  const pick = best as { split: [number, number]; f: number };
  const fits = (g: Geo): boolean => g.bounds.w <= room.w + 0.5 && g.bounds.h <= room.h + 0.5;
  let k = Math.min(MAX_K, pick.f);
  let geo = attempt(n, pick.split, k, [0, 0], [0, 0], text, on);
  while (!fits(geo) && k > MIN_K) {
    k = Math.max(MIN_K, k * 0.96);
    geo = attempt(n, pick.split, k, [0, 0], [0, 0], text, on);
  }
  if (!fits(geo)) throw new Error("this circuit is too big for its slot: put it in slot 'full', or draw fewer parts");
  // Stretch the loop toward the room it has, so a small circuit does not sit tiny in a big slot.
  const spareW = Math.max(0, Math.min(room.w * 0.92 - geo.bounds.w, geo.loop.w * 0.45));
  const spareH = Math.max(0, Math.min(room.h * 0.92 - geo.bounds.h, geo.loop.h * 0.45));
  const grown = attempt(n, pick.split, k, [spareW, spareH], [0, 0], text, on);
  const stretch: [number, number] = fits(grown) ? [spareW, spareH] : [0, 0];
  if (fits(grown)) geo = grown;
  const origin: Pt = [r.x + (r.w - geo.bounds.w) / 2 - geo.bounds.x, r.y + (r.h - geo.bounds.h) / 2 - geo.bounds.y];
  // The same loop moved to its place: its size fixed, so rounding cannot tip the growing loop another way.
  return attempt(n, pick.split, k, stretch, origin, text, on, [geo.loop.w, geo.loop.h]);
}
