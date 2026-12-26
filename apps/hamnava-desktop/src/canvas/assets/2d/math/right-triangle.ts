// A right triangle drawn to its true proportions: the right-angle mark, θ at one corner, and the sides named
// hypotenuse, opposite and adjacent relative to θ, so they swap when θ moves. Lengths are checked (Pythagoras)
// or derived, and SOH CAH TOA can be written out beside it.
import type { Asset2d } from "../../asset";
import type { AssetCard } from "../../card";
import { type Kit, type Place, type Pt, type Rect, type TextBox, COLORS, clamp01, drawLabel, line, paint, partial, poly, tint, union } from "../../../kit";
import { finite, fmt, fraction, lengthText, options, pick, segHits } from "./shared";

export const card: AssetCard = {
  id: "right-triangle",
  call: "kit.rightTriangle",
  mode: "2d",
  kind: "part",
  domain: "math",
  summary: "A true-to-scale right triangle with θ, sides named opposite/adjacent/hypotenuse, Pythagoras and SOH CAH TOA.",
  aliases: ["right angled triangle", "pythagoras", "pythagorean theorem", "trigonometry", "soh cah toa", "hypotenuse", "opposite and adjacent", "sin cos tan"],
  answers: [
    "which side is the opposite and which is the adjacent",
    "how do I find the missing side of a right triangle",
    "what does soh cah toa mean",
    "what is the hypotenuse",
  ],
  anchors: [
    { name: "hypotenuse", note: "the middle of the longest side, across from the right angle" },
    { name: "opposite", note: "the middle of the side across from θ" },
    { name: "adjacent", note: "the middle of the side next to θ that is not the hypotenuse" },
    { name: "theta", note: "inside the angle θ" },
    { name: "rightAngle", note: "the right-angle square" },
    { name: "otherAngle", note: "inside the third angle (90° − θ)" },
    { name: "A", note: "corner A, bottom left (B is the top, C the right angle)" },
  ],
  params: [
    { name: "opposite, adjacent, hypotenuse", note: "lengths relative to θ; give two and the third is worked out, or all three to check them" },
    { name: "degrees", note: "the size of θ, when you give one length or none", range: [1, 89] },
    { name: "theta", note: "where θ sits: 'A' (bottom left, default) or 'B' (top); moving it swaps opposite and adjacent" },
    { name: "ratios", note: "true writes sin, cos and tan of θ beside it, with the numbers when lengths are known" },
    { name: "roles", note: "false hides the words hypotenuse, opposite, adjacent", default: "true" },
    { name: "letters", note: "true labels the corners A, B, C" },
  ],
  facts: "The hypotenuse is always across from the right angle and is the longest side. Opposite is across from θ; adjacent touches θ. a² + b² = c². sin θ = opp/hyp, cos θ = adj/hyp, tan θ = opp/adj (SOH CAH TOA). The two acute angles add to 90°.",
  example: "const t = kit.rightTriangle({opposite: 3, adjacent: 4, ratios: true}); kit.leader('always the longest side', t + '.hypotenuse')",
};

const KEYS = ["opposite", "adjacent", "hypotenuse", "opp", "adj", "hyp", "degrees", "angle", "theta", "at", "ratios", "soh", "roles", "letters", "lengths", "units", "label"];
const LIKE = "{opposite: 3, adjacent: 4, ratios: true}";
const RATIO_LIMIT = 12;

/** The two legs (the side along the bottom AC and the side up BC) and the hypotenuse, after checking. */
export interface Solved { base: number; height: number; hyp: number; given: Set<"opposite" | "adjacent" | "hypotenuse">; thetaAt: "A" | "B" }

/** Which leg θ sees as opposite and which as adjacent. At A (bottom left) the far side BC is opposite. */
export function roles(thetaAt: "A" | "B"): { opposite: "BC" | "AC"; adjacent: "BC" | "AC"; hypotenuse: "AB" } {
  return thetaAt === "A" ? { opposite: "BC", adjacent: "AC", hypotenuse: "AB" } : { opposite: "AC", adjacent: "BC", hypotenuse: "AB" };
}

/** opposite, adjacent and hypotenuse from any two of them (or one and θ), checking Pythagoras when all three come. */
export function solveSides(o: { opposite?: number; adjacent?: number; hypotenuse?: number; degrees?: number }): { opposite: number; adjacent: number; hypotenuse: number } {
  let { opposite: op, adjacent: ad, hypotenuse: hy } = o;
  const deg = o.degrees;
  for (const [n, v] of [["opposite", op], ["adjacent", ad], ["hypotenuse", hy]] as const) {
    if (v !== undefined && !(v > 0)) throw new Error(`${n} must be a length more than 0; got ${v}`);
  }
  const given = [op, ad, hy].filter((v) => v !== undefined).length;
  if (given === 3) {
    const [a, b, c] = [op as number, ad as number, hy as number];
    if (c <= a || c <= b) throw new Error(`the hypotenuse (${fmt(c)}) must be the longest side: it is across from the right angle`);
    if (Math.abs(a * a + b * b - c * c) > 1e-6 * c * c) {
      throw new Error(`${fmt(a)}, ${fmt(b)}, ${fmt(c)} is not a right triangle: ${fmt(a)}² + ${fmt(b)}² = ${fmt(a * a + b * b)} but ${fmt(c)}² = ${fmt(c * c)}; the hypotenuse would be ${lengthText(Math.hypot(a, b), a * a + b * b, false)}`);
    }
  } else if (given === 2) {
    if (hy === undefined) hy = Math.hypot(op as number, ad as number);
    else {
      const leg = (op ?? ad) as number;
      if (hy <= leg) throw new Error(`the hypotenuse (${fmt(hy)}) must be longer than the other sides (${fmt(leg)}): it is across from the right angle`);
      const other = Math.sqrt(hy * hy - leg * leg);
      if (op === undefined) op = other; else ad = other;
    }
  } else {
    const d = deg ?? (given === 0 ? undefined : 45);
    if (given === 0 && d === undefined) { op = 3; ad = 4; hy = 5; }
    else {
      const th = ((d as number) * Math.PI) / 180;
      if (given === 0) { hy = 5; op = 5 * Math.sin(th); ad = 5 * Math.cos(th); }
      else if (op !== undefined) { hy = op / Math.sin(th); ad = op / Math.tan(th); }
      else if (ad !== undefined) { hy = ad / Math.cos(th); op = ad * Math.tan(th); }
      else { op = (hy as number) * Math.sin(th); ad = (hy as number) * Math.cos(th); }
    }
  }
  const out = { opposite: op as number, adjacent: ad as number, hypotenuse: hy as number };
  if (deg !== undefined && given >= 2) {
    const actual = (Math.atan2(out.opposite, out.adjacent) * 180) / Math.PI;
    if (Math.abs(actual - deg) > 0.5) throw new Error(`with those sides θ is ${fmt(actual, 1)}°, not ${fmt(deg)}°: give the sides or the angle, not both`);
  }
  return out;
}

/** n / d exactly, from the squares of the two lengths: "3/5", "√3/2", "√3/3", "1"; null when either square is
 *  not a whole number (the lengths are not whole numbers or square roots of them). */
export function exactRatio(n: number, d: number): string | null {
  const whole = (x: number): boolean => Math.abs(x - Math.round(x)) < 1e-6 && x < 1e6;
  const [n2, d2] = [n * n, d * d];
  if (!whole(n2) || !whole(d2)) return null;
  // √(p/q) = √(p·q) / q, then k√m / q in lowest terms.
  const g0 = gcd(Math.round(n2), Math.round(d2));
  const [p, q] = [Math.round(n2) / g0, Math.round(d2) / g0];
  let [k, m] = [1, p * q];
  for (let f = 2; f * f <= m; f++) while (m % (f * f) === 0) { m /= f * f; k *= f; }
  const g = gcd(k, q);
  const [top, bottom] = [k / g, q / g];
  if (m === 1) return fraction(top, bottom);
  const num = `${top === 1 ? "" : top}√${m}`;
  return bottom === 1 ? num : `${num}/${bottom}`;
}
function gcd(a: number, b: number): number {
  while (b) [a, b] = [b, a % b];
  return a;
}

/** A trig ratio as written in class: "= 3/5 = 0.6", "= √3/2 ≈ 0.866", or "≈ 0.42" when it has no exact form. */
export function ratioText(n: number, d: number): string {
  const v = n / d;
  const val = Math.abs(v - Number(v.toFixed(3))) < 1e-9 ? `= ${fmt(v, 3)}` : `≈ ${fmt(v, 3)}`;
  const exact = exactRatio(n, d);
  if (exact === null) return val;
  if (!exact.includes("/") && !exact.includes("√")) return `= ${exact}`;
  return `= ${exact} ${val}`;
}

function read(raw: unknown): { sides: { opposite: number; adjacent: number; hypotenuse: number }; given: string[]; thetaAt: "A" | "B"; ratios: boolean; roles: boolean; letters: boolean; lengths: boolean; units: string; degreesGiven: boolean } {
  const o = options(raw, "kit.rightTriangle", KEYS, LIKE);
  const len = (keys: string[], name: string): number | undefined => {
    const v = pick(o, ...keys);
    return v === undefined || v === null ? undefined : finite(v, name, "3");
  };
  const opposite = len(["opposite", "opp"], "opposite");
  const adjacent = len(["adjacent", "adj"], "adjacent");
  const hypotenuse = len(["hypotenuse", "hyp"], "hypotenuse");
  let degrees: number | undefined;
  const dRaw = pick(o, "degrees", "angle");
  if (dRaw !== undefined) {
    degrees = finite(dRaw, "degrees", "30");
    if (!(degrees > 0 && degrees < 90)) throw new Error(`θ in a right triangle is between 0° and 90°; got ${fmt(degrees)}°`);
    degrees = Math.min(89, Math.max(1, degrees));
  }
  const atRaw = pick(o, "theta", "at");
  const at = atRaw === undefined ? "A" : String(atRaw).trim().toUpperCase();
  const thetaAt = at === "A" || at === "BOTTOM" || at === "LEFT" ? "A" : at === "B" || at === "TOP" ? "B" : null;
  if (!thetaAt) throw new Error(`theta goes at corner 'A' (bottom left) or 'B' (top); C is the right angle. Got ${JSON.stringify(atRaw)}`);
  const sides = solveSides({ opposite, adjacent, hypotenuse, degrees });
  const given = [["opposite", opposite], ["adjacent", adjacent], ["hypotenuse", hypotenuse]].filter(([, v]) => v !== undefined).map(([n]) => n as string);
  const legRatio = Math.max(sides.opposite, sides.adjacent) / Math.min(sides.opposite, sides.adjacent);
  if (legRatio > RATIO_LIMIT) throw new Error(`one leg is ${fmt(legRatio, 1)} times the other: too thin to draw clearly; keep θ between 5° and 85°`);
  return {
    sides, given, thetaAt,
    ratios: Boolean(pick(o, "ratios", "soh")),
    roles: o.roles !== false,
    letters: Boolean(o.letters),
    lengths: o.lengths === undefined ? given.length > 0 : Boolean(o.lengths),
    units: typeof o.units === "string" ? ` ${o.units.slice(0, 6)}` : "",
    degreesGiven: degrees !== undefined,
  };
}

export function rightTriangle(kit: Kit, raw: unknown = {}): string {
  const v = read(raw);
  const place = (raw ?? {}) as Place;
  const { opposite, adjacent, hypotenuse } = v.sides;
  const map = roles(v.thetaAt);
  // The legs as drawn: AC along the bottom, BC straight up at C.
  const base = map.adjacent === "AC" ? adjacent : opposite;
  const height = map.adjacent === "AC" ? opposite : adjacent;
  const theta = (Math.atan2(opposite, adjacent) * 180) / Math.PI;
  const colors = { hypotenuse: COLORS.purple, opposite: COLORS.red, adjacent: COLORS.blue };
  const accent = paint(place.color, "ink");
  const exact = (n: number): boolean => Math.abs(n - Math.round(n)) < 1e-9;
  const sq = (n: number): number | null => (exact(n * n) ? Math.round(n * n) : null);
  const lenText = (name: "opposite" | "adjacent" | "hypotenuse"): string => {
    const n = v.sides[name];
    if (v.given.includes(name)) return `${fmt(n)}${v.units}`;
    // A worked-out side: exact as a surd when the given sides square to whole numbers.
    const others = (["opposite", "adjacent", "hypotenuse"] as const).filter((k) => k !== name);
    const ok = others.every((k) => sq(v.sides[k]) !== null);
    const square = ok ? (name === "hypotenuse" ? (sq(opposite) as number) + (sq(adjacent) as number) : (sq(hypotenuse) as number) - (sq(v.sides[others.find((k) => k !== "hypotenuse") as "opposite"]) as number)) : null;
    return `${lengthText(n, square, !ok)}${v.units}`;
  };

  return kit.add("rightTriangle", [raw], place, 1.3, (r) => {
    const m = kit.measure;
    // SOH CAH TOA beside the triangle, when asked for.
    const rows: { s: string; color: string }[] = [];
    if (v.ratios) {
      const known = v.lengths;
      const f = (n: number, d: number): string => (known ? ` ${ratioText(n, d)}` : "");
      rows.push({ s: `sin θ = opp / hyp${f(opposite, hypotenuse)}`, color: COLORS.red });
      rows.push({ s: `cos θ = adj / hyp${f(adjacent, hypotenuse)}`, color: COLORS.blue });
      rows.push({ s: `tan θ = opp / adj${f(opposite, adjacent)}`, color: COLORS.ink });
      if (known || v.degreesGiven) rows.push({ s: `θ ${exact(Number(theta.toFixed(6))) ? "=" : "≈"} ${fmt(theta, 1)}°`, color: COLORS.ink });
    }
    const probe = rows.map((row) => kit.text(m, row.s, 0, 0, { size: 26, weight: 700 }));
    const legendW = rows.length ? Math.max(...probe.map((t) => t.rect.w)) : 0;
    const rowH = 26 * 1.45;
    const GAP = rows.length ? 40 : 0;

    // Room round the triangle for the side names, then the largest true-to-scale triangle that fits.
    const margin = { l: 120, r: 130, t: 40, b: 70 };
    const fitIn = (w: number, h: number): number => Math.min((w - margin.l - margin.r) / base, (h - margin.t - margin.b) / height);
    const beside = fitIn(r.w - legendW - GAP, r.h);
    const under = rows.length ? fitIn(r.w, r.h - rows.length * rowH - 20) : -1;
    const below = under > beside * 1.15;
    const s = Math.max(1, below ? under : beside);
    const [tw, th] = [base * s, height * s];
    const blockW = below ? Math.max(tw + margin.l + margin.r, legendW) : tw + margin.l + margin.r + GAP + legendW;
    const blockH = below ? th + margin.t + margin.b + rows.length * rowH + 20 : th + margin.t + margin.b;
    const ox = r.x + (r.w - blockW) / 2 + (below ? (blockW - tw - margin.l - margin.r) / 2 : 0) + margin.l;
    const oy = r.y + (r.h - blockH) / 2 + margin.t;
    const A: Pt = [ox, oy + th];
    const C: Pt = [ox + tw, oy + th];
    const B: Pt = [ox + tw, oy];
    const side = { AB: [A, B] as [Pt, Pt], AC: [A, C] as [Pt, Pt], BC: [B, C] as [Pt, Pt] };
    const mid = ([p, q]: [Pt, Pt]): Pt => [(p[0] + q[0]) / 2, (p[1] + q[1]) / 2];
    const centroid: Pt = [(A[0] + B[0] + C[0]) / 3, (A[1] + B[1] + C[1]) / 3];

    // Each side's name and length, just outside its middle.
    const texts: TextBox[] = [];
    const sideTexts: { name: keyof typeof colors; ts: TextBox[] }[] = [];
    for (const name of ["hypotenuse", "opposite", "adjacent"] as const) {
      const seg = side[map[name]];
      const [p, q] = seg;
      const c = mid(seg);
      const len = Math.hypot(q[0] - p[0], q[1] - p[1]) || 1;
      let [nx, ny] = [-(q[1] - p[1]) / len, (q[0] - p[0]) / len];
      if (nx * (c[0] - centroid[0]) + ny * (c[1] - centroid[1]) < 0) [nx, ny] = [-nx, -ny];
      const lines: { s: string; size: number; weight: number }[] = [];
      if (v.roles) lines.push({ s: name, size: 26, weight: 700 });
      if (v.lengths) lines.push({ s: lenText(name), size: v.roles ? 24 : 28, weight: v.roles ? 600 : 700 });
      if (lines.length === 0) continue;
      const boxes = lines.map((ln) => kit.text(m, ln.s, 0, 0, { size: ln.size, weight: ln.weight, color: colors[name] }));
      const w = Math.max(...boxes.map((b) => b.rect.w));
      const h = boxes.reduce((sum, b) => sum + b.rect.h, 0);
      // Out from the side's middle along its normal, far enough that the whole block clears all three sides.
      const block = (off: number): TextBox[] => {
        const [cx, cy] = [c[0] + nx * off, c[1] + ny * off];
        let y = cy - h / 2;
        return lines.map((ln, i) => {
          const t = kit.text(m, ln.s, cx, y + boxes[i].rect.h / 2, { size: ln.size, weight: ln.weight, color: i === 0 ? colors[name] : COLORS.ink });
          y += boxes[i].rect.h;
          return t;
        });
      };
      const touches = (bs: TextBox[]): boolean => bs.some((b) => Object.values(side).some(([s0, s1]) => segHits(s0, s1, b.rect, 10)));
      let off = (w / 2) * Math.abs(nx) + (h / 2) * Math.abs(ny) + 18;
      let ts = block(off);
      for (let i = 0; i < 40 && touches(ts); i++) ts = block((off += 4));
      texts.push(...ts);
      sideTexts.push({ name, ts });
    }

    // θ: an arc inside its corner, the letter in the angle. The other acute angle gets a plain arc.
    const [T, U] = v.thetaAt === "A" ? [A, B] : [B, A];
    const angleAt = (P0: Pt, P1: Pt, P2: Pt): [number, number] => {
      const a1 = Math.atan2(P1[1] - P0[1], P1[0] - P0[0]);
      const a2 = Math.atan2(P2[1] - P0[1], P2[0] - P0[0]);
      return [a1, a2];
    };
    const arcPts = (P0: Pt, a1: number, a2: number, rad: number): Pt[] => {
      let d = a2 - a1;
      while (d > Math.PI) d -= 2 * Math.PI;
      while (d < -Math.PI) d += 2 * Math.PI;
      return Array.from({ length: 25 }, (_, i): Pt => [P0[0] + rad * Math.cos(a1 + (d * i) / 24), P0[1] + rad * Math.sin(a1 + (d * i) / 24)]);
    };
    const shortest = Math.min(tw, th, Math.hypot(tw, th));
    const rad = Math.max(22, Math.min(56, shortest * 0.28));
    const [t1, t2] = angleAt(T, C, U);
    const thetaArc = arcPts(T, t1, t2, rad);
    const [u1, u2] = angleAt(U, C, T);
    const otherArc = arcPts(U, u1, u2, rad * 0.8);
    const bis = (P0: Pt, a1: number, a2: number, k: number): Pt => {
      const [x, y] = [Math.cos(a1) + Math.cos(a2), Math.sin(a1) + Math.sin(a2)];
      const n = Math.hypot(x, y) || 1;
      return [P0[0] + (x / n) * k, P0[1] + (y / n) * k];
    };
    // The θ sign sits inside the angle, a little past the arc; in a thin angle it moves out until it fits.
    const halfAngle = Math.abs(Math.atan2(Math.sin(t2 - t1), Math.cos(t2 - t1))) / 2;
    const thetaDist = Math.max(rad + 22, 20 / Math.max(0.15, Math.sin(halfAngle)));
    const thetaText = kit.text(m, "θ", ...bis(T, t1, t2, thetaDist), { size: 30, weight: 700, color: accent });
    texts.push(thetaText);

    // The right-angle square at C.
    const sqr = Math.max(14, Math.min(30, shortest * 0.16));
    const square: Pt[] = [[C[0] - sqr, C[1]], [C[0] - sqr, C[1] - sqr], [C[0], C[1] - sqr]];

    const letters: TextBox[] = [];
    if (v.letters) {
      const at = (P0: Pt, s2: string): TextBox => {
        const [dx, dy] = [P0[0] - centroid[0], P0[1] - centroid[1]];
        const n = Math.hypot(dx, dy) || 1;
        return kit.text(m, s2, P0[0] + (dx / n) * 26, P0[1] + (dy / n) * 26, { size: 28, weight: 700, color: COLORS.grey });
      };
      letters.push(at(A, "A"), at(B, "B"), at(C, "C"));
      texts.push(...letters);
    }

    // The legend, beside or below.
    const lx = below ? r.x + (r.w - legendW) / 2 : ox + tw + margin.r + GAP;
    const ly = below ? oy + th + margin.b + 20 : oy + th / 2 - (rows.length * rowH) / 2;
    const legend = rows.map((row, i) => kit.text(m, row.s, lx, ly + rowH * (i + 0.5), { size: 26, weight: 700, color: row.color, align: "left", max: r.w }));
    texts.push(...legend);

    const hull: Pt[] = [A, B, C];
    const anchors: Record<string, Pt> = {
      hypotenuse: mid(side.AB), opposite: mid(side[map.opposite]), adjacent: mid(side[map.adjacent]),
      theta: bis(T, t1, t2, rad * 0.6), otherAngle: bis(U, u1, u2, rad * 0.5), rightAngle: [C[0] - sqr / 2, C[1] - sqr / 2],
      A, B, C,
    };
    const fill = tint(COLORS.teal, 0.88);
    return {
      bounds: union([{ x: A[0], y: B[1], w: tw, h: th } as Rect, ...texts.map((t) => t.rect)]), texts, hull, anchors,
      strokes: [[A, B], [B, C], [C, A], square, thetaArc, otherArc],
      draw: (c, p) => {
        const show = (a: number, b: number): number => clamp01((p - a) / (b - a));
        const k = show(0, 0.45);
        c.globalAlpha = k;
        poly(c, [A, B, C], fill);
        c.globalAlpha = 1;
        for (const name of ["adjacent", "opposite", "hypotenuse"] as const) {
          line(c, partial(side[map[name]], k), colors[name], 5);
        }
        const q = show(0.4, 0.7);
        if (q > 0) {
          line(c, partial(square, q), COLORS.ink, 2.5);
          line(c, partial(thetaArc, q), accent, 3);
          line(c, partial(otherArc, q), COLORS.grey, 2);
        }
        for (const t of texts) drawLabel(c, t, show(legend.includes(t) ? 0.7 : 0.55, 1));
      },
    };
  }, "full");
}

export const asset: Asset2d = {
  card,
  build: rightTriangle,
  gallery: [
    "kit.rightTriangle({opposite: 3, adjacent: 4, theta: 'B', ratios: true})",
    "kit.rightTriangle({hypotenuse: 13, adjacent: 12, letters: true})",
    "kit.rightTriangle({degrees: 30, hypotenuse: 2, ratios: true, slot: 'left-half'})",
    "kit.rightTriangle({slot: 'top-left'})",
    "const t = kit.rightTriangle({opposite: 1, adjacent: 2, units: 'm'}); kit.leader('across from θ', t + '.opposite'); kit.leader('next to θ', t + '.adjacent'); kit.leader('the square means 90°', t + '.rightAngle')",
  ],
};
