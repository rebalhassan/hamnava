// 2D vectors on a square grid: one vector with its components, size and direction, or two combined (head to
// tail, the parallelogram, a − b) or one scaled. The arithmetic is done here, so the resultant is always right.
import type { Asset2d } from "../../asset";
import type { AssetCard } from "../../card";
import { type Kit, type Place, type Pt, type Rect, type TextBox, COLORS, arrowLine, clamp01, drawLabel, line, paint, partial, union } from "../../../kit";
import { niceStep } from "./number-line";
import { dashed, finite, fmt, lengthText, options, pick, segHits, tidy } from "./shared";

export const card: AssetCard = {
  id: "vector",
  call: "kit.vector",
  mode: "2d",
  kind: "part",
  domain: "math",
  summary: "2D vectors on a grid: components, magnitude and angle, a + b head to tail or as a parallelogram, a − b, k·a.",
  aliases: ["vectors", "vector addition", "resultant", "components", "magnitude", "direction", "displacement", "force diagram", "parallelogram law"],
  answers: [
    "how do you add two vectors",
    "what is the resultant of two forces",
    "how do I find the magnitude and direction of a vector",
    "what does it mean to split a vector into components",
  ],
  anchors: [
    { name: "tail", note: "where vector a starts" },
    { name: "head", note: "the tip of vector a" },
    { name: "xComponent", note: "the middle of a's dashed x part (shown with components: true)" },
    { name: "yComponent", note: "the middle of a's dashed y part (shown with components: true)" },
    { name: "b", note: "the middle of vector b (bHead is its tip)" },
    { name: "resultant", note: "the middle of the answer vector: a + b, a − b or k·a (resultantHead is its tip)" },
    { name: "origin", note: "where the axes cross" },
  ],
  params: [
    { name: "a", note: "the first vector as [x, y], like [3, 2]" },
    { name: "b", note: "a second vector [x, y], for add, parallelogram and subtract" },
    { name: "op", note: "'add' (head to tail), 'parallelogram', 'subtract' (a − b) or 'scale' (k·a); left out: add when b is given" },
    { name: "k", note: "the scale factor for op 'scale', like 2 or -0.5", range: [-5, 5], default: "2" },
    { name: "components", note: "true draws a's dashed x and y parts; default on for a single vector" },
    { name: "angle", note: "true marks a's angle from the +x axis; default on for a single vector" },
    { name: "names", note: "two short names for a and b, like ['F1', 'F2'] or ['u', 'v']", default: "['a', 'b']" },
    { name: "grid", note: "false hides the grid and axes for a free vector", default: "true" },
    { name: "from", note: "where a's tail sits, [x, y]", default: "[0, 0]" },
  ],
  facts: "a + b = (a_x + b_x, a_y + b_y). |a| = √(a_x² + a_y²). The angle is measured anticlockwise from the +x axis, 0° to 360°. Head to tail and the parallelogram give the same resultant. a − b runs from the tip of b to the tip of a. k·a is parallel to a, |k| times as long, and flips when k < 0.",
  example: "const v = kit.vector({a: [3, 2], b: [1, -3], components: true}); kit.leader('same start, same finish', v + '.resultant')",
};

const KEYS = ["a", "b", "op", "mode", "show", "k", "scale", "components", "angle", "names", "name", "grid", "from", "tail", "vectors", "label"];
const LIKE = "{a: [3, 2], b: [1, -3], op: 'add'}";
const OPS: Record<string, Op> = {
  add: "add", sum: "add", "+": "add", "head-to-tail": "add", headtotail: "add", plus: "add",
  parallelogram: "parallelogram",
  subtract: "subtract", difference: "subtract", minus: "subtract", "-": "subtract", sub: "subtract",
  scale: "scale", multiply: "scale", scalar: "scale", times: "scale",
  single: "single", none: "single", components: "single",
};
type Op = "single" | "add" | "parallelogram" | "subtract" | "scale";
export type Vec = [number, number];

function vec(v: unknown, name: string): Vec {
  let pair: unknown[] | undefined;
  if (Array.isArray(v)) pair = v;
  else if (v && typeof v === "object") { const o = v as Record<string, unknown>; pair = [o.x, o.y]; }
  if (!pair || pair.length !== 2) throw new Error(`${name} must be [x, y], like [3, 2]; got ${JSON.stringify(v) ?? String(v)}`);
  const out: Vec = [finite(pair[0], `${name}'s x`, "3"), finite(pair[1], `${name}'s y`, "2")];
  if (out.some((n) => Math.abs(n) > 1000)) throw new Error(`${name} is too big to draw: keep each part within ±1000`);
  return out;
}

export const add = (a: Vec, b: Vec): Vec => [tidy(a[0] + b[0]), tidy(a[1] + b[1])];
export const sub = (a: Vec, b: Vec): Vec => [tidy(a[0] - b[0]), tidy(a[1] - b[1])];
export const times = (k: number, a: Vec): Vec => [tidy(k * a[0]), tidy(k * a[1])];
export const magnitude = (a: Vec): number => Math.hypot(a[0], a[1]);
/** The angle from the +x axis, anticlockwise, in degrees from 0 up to 360. */
export function angleOf(a: Vec): number {
  const d = (Math.atan2(a[1], a[0]) * 180) / Math.PI;
  return tidy(d < 0 ? d + 360 : d);
}
/** "|a| = √13 ≈ 3.61": exact when the parts are whole numbers. */
export function magnitudeText(a: Vec): string {
  const sq = a[0] * a[0] + a[1] * a[1];
  return lengthText(magnitude(a), Number.isInteger(tidy(sq)) ? tidy(sq) : null, false);
}
export const vecText = (a: Vec): string => `(${fmt(a[0], 2)}, ${fmt(a[1], 2)})`;
const degText = (d: number): string => `${fmt(d, 1)}°`;

/** What the call asks for, read and checked. */
export function readVector(raw: unknown): { a: Vec; b?: Vec; op: Op; k: number; tail: Vec; names: [string, string]; components: boolean; angle: boolean; grid: boolean; notes: string[] } {
  const o = options(raw, "kit.vector", KEYS, LIKE);
  const list = Array.isArray(o.vectors) ? o.vectors : undefined;
  const aRaw = o.a ?? list?.[0];
  if (aRaw === undefined) throw new Error(`kit.vector needs a, the vector as [x, y]: like kit.vector(${LIKE})`);
  const a = vec(aRaw, "a");
  const bRaw = o.b ?? list?.[1];
  const b = bRaw === undefined ? undefined : vec(bRaw, "b");
  const opRaw = pick(o, "op", "mode", "show");
  let op: Op;
  if (opRaw === undefined) op = b ? "add" : o.k !== undefined || o.scale !== undefined ? "scale" : "single";
  else {
    const found = OPS[String(opRaw).toLowerCase().trim()];
    if (!found) throw new Error(`op "${String(opRaw)}" is not one of add, parallelogram, subtract, scale`);
    op = found;
  }
  if ((op === "add" || op === "parallelogram" || op === "subtract") && !b) throw new Error(`op '${op}' needs b too, like {a: [3, 2], b: [1, -3], op: '${op}'}`);
  if (a[0] === 0 && a[1] === 0) throw new Error("a is the zero vector [0, 0]: it has no direction to draw; give it a length");
  const notes: string[] = [];
  let k = 2;
  const kRaw = pick(o, "k", "scale");
  if (kRaw !== undefined) {
    k = finite(kRaw, "k", "2 or -0.5");
    if (k === 0) throw new Error("k = 0 gives the zero vector, which has nothing to draw: use a k like 2 or -0.5");
    if (Math.abs(k) > 5) { notes.push(`k ${fmt(k)} clamped to ±5`); k = Math.sign(k) * 5; }
  }
  const namesRaw = pick(o, "names", "name");
  const nameList = Array.isArray(namesRaw) ? namesRaw : typeof namesRaw === "string" ? [namesRaw] : [];
  const names: [string, string] = [String(nameList[0] ?? "a").slice(0, 6), String(nameList[1] ?? "b").slice(0, 6)];
  const single = op === "single" || op === "scale";
  const tailRaw = pick(o, "from", "tail");
  return {
    a, b: op === "single" || op === "scale" ? undefined : b, op, k, names, notes,
    tail: tailRaw === undefined ? [0, 0] : vec(tailRaw, "from"),
    components: o.components === undefined ? op === "single" : Boolean(o.components),
    angle: o.angle === undefined ? single && op === "single" : Boolean(o.angle),
    grid: o.grid !== false,
  };
}

/** The resultant the picture shows, and where each drawn arrow runs (in grid units). */
export function solve(v: { a: Vec; b?: Vec; op: Op; k: number; tail: Vec }): {
  arrows: { from: Vec; to: Vec; role: "a" | "b" | "ghostA" | "ghostB" | "result" }[]; result?: Vec;
} {
  const { a, b, op, k, tail } = v;
  const headA = add(tail, a);
  if (op === "single") return { arrows: [{ from: tail, to: headA, role: "a" }] };
  if (op === "scale") {
    const r = times(k, a);
    // k·a beside a, its tail one unit off a's line, so the two never sit on top of each other.
    const off: Vec = Math.abs(a[0]) >= Math.abs(a[1]) ? [0, a[0] >= 0 ? -1 : 1] : [a[1] >= 0 ? 1 : -1, 0];
    const start = add(tail, off);
    return { arrows: [{ from: tail, to: headA, role: "a" }, { from: start, to: add(start, r), role: "result" }], result: r };
  }
  const bb = b as Vec;
  if (op === "add") {
    const r = add(a, bb);
    return { arrows: [{ from: tail, to: headA, role: "a" }, { from: headA, to: add(headA, bb), role: "b" }, { from: tail, to: add(tail, r), role: "result" }], result: r };
  }
  if (op === "parallelogram") {
    const r = add(a, bb);
    const headB = add(tail, bb);
    return {
      arrows: [
        { from: headA, to: add(headA, bb), role: "ghostB" }, { from: headB, to: add(headB, a), role: "ghostA" },
        { from: tail, to: headA, role: "a" }, { from: tail, to: headB, role: "b" }, { from: tail, to: add(tail, r), role: "result" },
      ],
      result: r,
    };
  }
  // a − b: both from one tail, the difference from b's tip to a's tip.
  const r = sub(a, bb);
  const headB = add(tail, bb);
  return { arrows: [{ from: tail, to: headA, role: "a" }, { from: tail, to: headB, role: "b" }, { from: headB, to: add(headB, r), role: "result" }], result: r };
}

export function vector(kit: Kit, raw: unknown = {}, more?: unknown): string {
  // vector([3, 2]) and vector([3, 2], [1, -3]) read as a and b.
  if (Array.isArray(raw) && raw.length === 2 && raw.every((n) => typeof n === "number" || typeof n === "string")) {
    raw = Array.isArray(more) ? { a: raw, b: more } : { ...(more && typeof more === "object" ? more : {}), a: raw };
  }
  const v = readVector(raw);
  const place = (raw ?? {}) as Place;
  const { arrows, result } = solve(v);
  const colA = paint(place.color, "teal");
  const colB = COLORS.copper;
  const colR = COLORS.purple;
  const [na, nb] = v.names;
  const rName = v.op === "add" || v.op === "parallelogram" ? `${na} + ${nb}` : v.op === "subtract" ? `${na} − ${nb}` : `${fmt(v.k)}${na}`;

  // The grid's extent: every arrow's ends and the origin, a unit of margin round them.
  const xs = [0, ...arrows.flatMap((ar) => [ar.from[0], ar.to[0]])];
  const ys = [0, ...arrows.flatMap((ar) => [ar.from[1], ar.to[1]])];
  const span = Math.max(Math.max(...xs) - Math.min(...xs), Math.max(...ys) - Math.min(...ys));
  const unit = span > 24 ? niceStep(span, 16) : span < 3 ? 0.5 : 1;
  const gx0 = Math.floor(Math.min(...xs) / unit - 1) * unit;
  const gx1 = Math.ceil(Math.max(...xs) / unit + 1) * unit;
  const gy0 = Math.floor(Math.min(...ys) / unit - 1) * unit;
  const gy1 = Math.ceil(Math.max(...ys) / unit + 1) * unit;

  return kit.add("vector", [raw, more], place, 1.6, (r) => {
    const m = kit.measure;
    // The legend: each vector's parts in its colour, then size and direction.
    const rows: { s: string; color: string }[] = [{ s: `${na} = ${vecText(v.a)}`, color: colA }];
    if (v.b) rows.push({ s: `${nb} = ${vecText(v.b)}`, color: colB });
    if (result) rows.push({ s: `${rName} = ${vecText(result)}`, color: colR });
    const main = result ?? v.a;
    const mainName = result ? rName : na;
    const size = magnitudeText(main);
    rows.push({ s: `|${mainName}| ${size.startsWith("≈") ? size : `= ${size}`}`, color: COLORS.ink });
    rows.push({ s: `angle = ${degText(angleOf(main))}`, color: COLORS.ink });
    for (const note of v.notes) rows.push({ s: note, color: COLORS.grey });
    const probe = rows.map((row) => kit.text(m, row.s, 0, 0, { size: 26, weight: 700 }));
    const legendW = Math.min(r.w, Math.max(...probe.map((t) => t.rect.w)) + 4);
    const rowH = 26 * 1.4;
    const legendH = rows.length * rowH;
    const [cols, lines] = [(gx1 - gx0) / unit, (gy1 - gy0) / unit];

    // Square cells, as large as the rect allows with the legend beside the grid, or under it when that is roomier.
    const GAP = 28;
    const beside = Math.min((r.w - legendW - GAP) / cols, (r.h - 20) / lines, 90);
    const under = Math.min((r.w - 20) / cols, (r.h - legendH - GAP - 10) / lines, 90);
    const below = under > beside * 1.1;
    const cell = Math.max(4, below ? under : beside);
    const gw = cols * cell;
    const gh = lines * cell;
    const [left, top] = below
      ? [r.x + (r.w - gw) / 2, r.y + (r.h - gh - GAP - legendH) / 2]
      : [r.x + (r.w - gw - GAP - legendW) / 2, r.y + (r.h - gh) / 2];
    const P = (p: Vec): Pt => [left + ((p[0] - gx0) / unit) * cell, top + ((gy1 - p[1]) / unit) * cell];
    const box: Rect = { x: left, y: top, w: gw, h: gh };
    const lx = below ? r.x + (r.w - legendW) / 2 : left + gw + GAP;
    const ly = below ? top + gh + GAP : r.y + (r.h - legendH) / 2;
    const texts: TextBox[] = rows.map((row, i) => kit.text(m, row.s, lx, ly + rowH * (i + 0.5), { size: 26, weight: 700, color: row.color, align: "left", max: r.w }));
    const taken: Rect[] = texts.map((t) => t.rect);

    // Each arrow's name beside its middle, on the side away from the rest of the picture.
    const centroid: Pt = P([(gx0 + gx1) / 2, (gy0 + gy1) / 2]);
    const mid = (ar: { from: Vec; to: Vec }): Pt => { const [p, q] = [P(ar.from), P(ar.to)]; return [(p[0] + q[0]) / 2, (p[1] + q[1]) / 2]; };
    const nameAt = (ar: { from: Vec; to: Vec }, s: string, color: string): TextBox => {
      const [p, q] = [P(ar.from), P(ar.to)];
      const len = Math.hypot(q[0] - p[0], q[1] - p[1]) || 1;
      let [nx, ny] = [-(q[1] - p[1]) / len, (q[0] - p[0]) / len];
      const c = mid(ar);
      const probeT = kit.text(m, s, 0, 0, { size: 28, weight: 700 });
      if (v.op !== "parallelogram" && nx * (c[0] - centroid[0]) + ny * (c[1] - centroid[1]) < 0) [nx, ny] = [-nx, -ny];
      const off = (probeT.rect.w / 2) * Math.abs(nx) + (probeT.rect.h / 2) * Math.abs(ny) + 10;
      const t = kit.text(m, s, c[0] + nx * off, c[1] + ny * off, { size: 28, weight: 700, color });
      return t;
    };
    const anchors: Record<string, Pt> = { origin: P([0, 0]), tail: P(v.tail), head: P(add(v.tail, v.a)) };
    const shown = arrows.filter((ar) => ar.role === "a" || ar.role === "b" || ar.role === "result");
    const names: TextBox[] = [];
    for (const ar of shown) {
      const [s, color] = ar.role === "a" ? [na, colA] : ar.role === "b" ? [nb, colB] : [rName, colR];
      const t = nameAt(ar, s, color);
      // A name the legend or another name already sits on moves outward a little.
      for (let i = 0; i < 12 && (taken.some((u) => overlapR(u, t.rect))); i++) t.rect.y += (t.rect.y < mid(ar)[1] ? -1 : 1) * 6;
      taken.push(t.rect);
      names.push(t);
      if (ar.role === "b") { anchors.b = mid(ar); anchors.bHead = P(ar.to); anchors.bTail = P(ar.from); }
      if (ar.role === "result") { anchors.resultant = mid(ar); anchors.resultantHead = P(ar.to); }
    }

    // Components of a: along x from the tail, then up (or down) to the head; each labelled with its value.
    const comps: { pts: Pt[]; t: TextBox }[] = [];
    if (v.components) {
      const corner = P([v.tail[0] + v.a[0], v.tail[1]]);
      const [t0, h0] = [P(v.tail), P(add(v.tail, v.a))];
      if (v.a[0] !== 0) {
        // Outside the triangle first, then the other side, stepping out until clear of every arrow and label.
        const below = v.a[1] >= 0 ? 1 : -1;
        const xAt = (dy: number): TextBox => kit.text(m, fmt(v.a[0], 2), (t0[0] + corner[0]) / 2, corner[1] + dy, { size: 24, weight: 700, color: COLORS.blue });
        const tries = [22, 34, 48, 62].flatMap((k) => [below * k, -below * k]).map(xAt);
        const t = tries.find((c) => !arrows.some((ar) => segHits(P(ar.from), P(ar.to), c.rect, 6)) && !taken.some((u) => overlapR(u, c.rect))) ?? tries[0];
        taken.push(t.rect);
        comps.push({ pts: [t0, corner], t });
        anchors.xComponent = [(t0[0] + corner[0]) / 2, corner[1]];
      }
      if (v.a[1] !== 0) {
        const probeT = kit.text(m, fmt(v.a[1], 2), 0, 0, { size: 24, weight: 700 });
        // Outside the triangle first; the other side when an arrow runs there.
        const sides = v.a[0] >= 0 ? [1, -1] : [-1, 1];
        const at = (side: number): TextBox => kit.text(m, fmt(v.a[1], 2), corner[0] + side * (probeT.rect.w / 2 + 12), (corner[1] + h0[1]) / 2, { size: 24, weight: 700, color: COLORS.red });
        const t = sides.map(at).find((c) => !arrows.some((ar) => segHits(P(ar.from), P(ar.to), c.rect)) && !taken.some((u) => overlapR(u, c.rect))) ?? at(sides[0]);
        taken.push(t.rect);
        comps.push({ pts: [corner, h0], t });
        anchors.yComponent = [corner[0], (corner[1] + h0[1]) / 2];
      }
    }

    // The angle of a from +x: an arc at the tail, its value just outside.
    let arc: { pts: Pt[]; t: TextBox } | null = null;
    if (v.angle) {
      const deg = angleOf(v.a);
      const rad = Math.min(cell * 0.9, 0.45 * magnitude(v.a) / unit * cell, 64);
      const t0 = P(v.tail);
      const pts: Pt[] = Array.from({ length: 41 }, (_, i): Pt => {
        const th = ((deg * i) / 40) * (Math.PI / 180);
        return [t0[0] + rad * Math.cos(th), t0[1] - rad * Math.sin(th)];
      });
      const half = (deg / 2) * (Math.PI / 180);
      const s = `θ = ${degText(deg)}`;
      const probeT = kit.text(m, s, 0, 0, { size: 24, weight: 700 });
      const reach = rad + 10 + (probeT.rect.w / 2) * Math.abs(Math.cos(half)) + (probeT.rect.h / 2) * Math.abs(Math.sin(half));
      // Along the bisector, further out until it clears every arrow; else just past the arc, on the far side of +x.
      const at = (f: number, th: number): TextBox => kit.text(m, s, t0[0] + reach * f * Math.cos(th), t0[1] - reach * f * Math.sin(th), { size: 24, weight: 700, color: COLORS.ink });
      const tries = [...[1, 1.3, 1.7, 2.2].map((f) => at(f, half)), at(1, -0.35), at(1.3, -0.35)];
      const clear = (c: TextBox): boolean => !arrows.some((ar) => segHits(P(ar.from), P(ar.to), c.rect))
        && !comps.some((cpt) => segHits(cpt.pts[0], cpt.pts[1], c.rect)) && !taken.some((u) => overlapR(u, c.rect));
      const t = tries.find(clear) ?? tries[0];
      taken.push(t.rect);
      arc = { pts, t };
      anchors.angle = pts[20];
    }

    const allTexts = [...texts, ...names, ...comps.map((cpt) => cpt.t), ...(arc ? [arc.t] : [])];
    const gridLines: Pt[][] = [];
    for (let x = gx0; x <= gx1 + 1e-9; x += unit) gridLines.push([P([x, gy0]), P([x, gy1])]);
    for (let y = gy0; y <= gy1 + 1e-9; y += unit) gridLines.push([P([gx0, y]), P([gx1, y])]);
    const tickTexts: TextBox[] = [];
    if (v.grid) {
      // Axis numbers every unit when they fit, else every other one; along the bottom and left edges.
      const every = cell >= 34 ? 1 : cell >= 18 ? 2 : 5;
      for (let x = gx0 + unit; x < gx1 - 1e-9; x += unit) {
        const k = Math.round(x / unit);
        if (k % every !== 0 || Math.abs(x) < 1e-9) continue;
        const [px] = P([x, 0]);
        tickTexts.push(kit.text(m, fmt(x, 2), px, P([0, 0])[1] + 16, { size: 16, weight: 600, color: COLORS.grey }));
      }
      for (let y = gy0 + unit; y < gy1 - 1e-9; y += unit) {
        const k = Math.round(y / unit);
        if (k % every !== 0 || Math.abs(y) < 1e-9) continue;
        const [, py] = P([0, y]);
        tickTexts.push(kit.text(m, fmt(y, 2), P([0, 0])[0] - 8, py, { size: 16, weight: 600, color: COLORS.grey, align: "right" }));
      }
    }
    // Tick numbers give way to anything bolder.
    const ticksKept = tickTexts.filter((t) => !allTexts.some((u) => overlapR(u.rect, t.rect))
      && !arrows.some((ar) => segHits(P(ar.from), P(ar.to), t.rect, 0)));
    const everything = [...ticksKept, ...allTexts];
    // An open diagram: notes may sit on the grid's empty squares, clear of the axes, arrows and components.
    const o0 = P([0, 0]);
    const strokes: Pt[][] = [
      ...arrows.map((ar) => [P(ar.from), P(ar.to)]),
      ...comps.map((cpt) => cpt.pts),
      ...(arc ? [arc.pts] : []),
      ...(v.grid ? [[[box.x, o0[1]], [box.x + box.w + 10, o0[1]]], [[o0[0], box.y + box.h], [o0[0], box.y - 10]]] as Pt[][] : []),
    ];
    return {
      bounds: union([box, ...everything.map((t) => t.rect)]), texts: everything, strokes, anchors,
      draw: (c, p) => {
        const show = (s: number, e: number): number => clamp01((p - s) / (e - s));
        const g = show(0, 0.25);
        c.globalAlpha = g;
        if (v.grid) {
          for (const gl of gridLines) line(c, gl, "#e2dccf", 1.5);
          const o = P([0, 0]);
          arrowLine(c, [[box.x, o[1]], [box.x + box.w + 10, o[1]]], COLORS.ink, 2.5, 12);
          arrowLine(c, [[o[0], box.y + box.h], [o[0], box.y - 10]], COLORS.ink, 2.5, 12);
          for (const t of ticksKept) drawLabel(c, t, g);
        }
        c.globalAlpha = 1;
        const order = arrows.map((ar, i) => ({ ar, i }));
        const n = order.length;
        for (const { ar, i } of order) {
          const k = show(0.2 + (0.55 * i) / n, 0.2 + (0.55 * (i + 1)) / n);
          if (k <= 0) continue;
          const pts = partial([P(ar.from), P(ar.to)], k);
          if (ar.role === "ghostA" || ar.role === "ghostB") { dashed(c, pts, ar.role === "ghostA" ? colA : colB, 2.5); continue; }
          const color = ar.role === "a" ? colA : ar.role === "b" ? colB : colR;
          arrowLine(c, pts, color, ar.role === "result" ? 5 : 4.5, 18);
        }
        const late = show(0.75, 1);
        for (const cpt of comps) dashed(c, partial(cpt.pts, late), cpt.t.color, 3);
        if (arc) line(c, partial(arc.pts, late), COLORS.ink, 2.5);
        for (const t of [...names, ...comps.map((cpt) => cpt.t), ...(arc ? [arc.t] : [])]) drawLabel(c, t, late);
        for (const t of texts) drawLabel(c, t, show(0.6, 1));
      },
    };
  }, "full");
}

function overlapR(a: Rect, b: Rect): boolean {
  return a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h;
}
export const asset: Asset2d = {
  card,
  build: vector,
  gallery: [
    "const v = kit.vector({a: [4, 3]}); kit.leader('length 5', v + '.head')",
    "kit.vector({a: [3, 1], b: [1, 2], op: 'parallelogram'})",
    "kit.vector({a: [4, 2], b: [1, 3], op: 'subtract'})",
    "kit.vector({a: [2, -1], op: 'scale', k: -1.5, slot: 'left-half'})",
    "const v = kit.vector({a: [-3, 2], b: [5, 1], names: ['F1', 'F2'], slot: 'right-half'}); kit.leader('net force', v + '.resultant'); kit.leader('first push', v + '.tail')",
  ],
};
