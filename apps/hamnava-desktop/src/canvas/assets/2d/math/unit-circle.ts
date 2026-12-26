// The unit circle: an angle θ from the +x axis, cos θ and sin θ as the point's projections (with exact values at
// the special angles), tan θ on the tangent line, the special angles round the rim and the quadrant signs (ASTC).
import type { Asset2d } from "../../asset";
import type { AssetCard } from "../../card";
import { type Kit, type Place, type Pt, type Rect, type TextBox, COLORS, arrowLine, clamp01, drawLabel, line, partial, union } from "../../../kit";
import { dashed, dot, finite, fmt, fraction, options, pick, ring, segHits } from "./shared";

export const card: AssetCard = {
  id: "unit-circle",
  call: "kit.unitCircle",
  mode: "2d",
  kind: "part",
  domain: "math",
  summary: "The unit circle: angle θ, cos θ and sin θ as projections with exact values, tan, special angles, ASTC signs.",
  aliases: ["unit circle", "trig circle", "sine and cosine", "special angles", "radians", "astc", "cast diagram", "trigonometric functions"],
  answers: [
    "what is sin and cos",
    "why is sin 30 equal to one half",
    "what are the exact values of sin cos and tan",
    "which trig functions are positive in each quadrant",
  ],
  anchors: [
    { name: "point", note: "the point (cos θ, sin θ) on the circle" },
    { name: "cos", note: "the middle of the cos θ line along the x axis" },
    { name: "sin", note: "the middle of the sin θ line, straight up or down to the point" },
    { name: "angle", note: "on the arc that marks θ" },
    { name: "origin", note: "the centre of the circle" },
    { name: "radius", note: "the middle of the radius, length 1 (with tan: true there is also tan, the middle of the tan θ line)" },
    { name: "quadrant1", note: "inside the first quadrant (quadrant2, 3, 4 go anticlockwise)" },
  ],
  params: [
    { name: "degrees", note: "θ in degrees, like 30 or 135", range: [-720, 720], default: "30" },
    { name: "radians", note: "θ in radians instead: 'π/6', '3pi/4' or a number like 2.1" },
    { name: "tan", note: "true draws tan θ on the tangent line at x = 1" },
    { name: "special", note: "true marks the special angles 0°, 30°, 45°, 60°, 90°... round the rim" },
    { name: "signs", note: "true writes which ratios are positive in each quadrant (All, Sin, Tan, Cos)" },
  ],
  facts: "On a circle of radius 1 the point at angle θ is (cos θ, sin θ), so cos θ is how far across and sin θ how far up. cos²θ + sin²θ = 1. tan θ = sin θ / cos θ, undefined at 90° and 270°. sin 30° = 1/2, cos 30° = √3/2, sin 45° = cos 45° = √2/2, tan 60° = √3. Positive: All in quadrant 1, Sin in 2, Tan in 3, Cos in 4.",
  example: "const u = kit.unitCircle({degrees: 30}); kit.leader('how far up', u + '.sin')",
};

const KEYS = ["degrees", "deg", "angle", "theta", "radians", "rad", "tan", "special", "signs", "astc", "quadrants", "unit", "values"];
const LIKE = "{degrees: 30, tan: true}";

/** The exact values at the special angles of the first quadrant: [cos, sin, tan]. */
const EXACT: Record<number, [string, string, string | null]> = {
  0: ["1", "0", "0"],
  30: ["√3/2", "1/2", "√3/3"],
  45: ["√2/2", "√2/2", "1"],
  60: ["1/2", "√3/2", "√3"],
  90: ["0", "1", null],
};

/** `deg` brought into [0, 360). */
export const norm = (deg: number): number => Number((((deg % 360) + 360) % 360).toFixed(9)) % 360;

/** cos, sin and tan of `deg` exactly ("√3/2", "−1/2"), when it is a multiple of 30° or 45°; tan is null where
 *  it is undefined (90°, 270°). null when the angle is not special. */
export function exactTrig(deg: number): { cos: string; sin: string; tan: string | null } | null {
  const d = norm(deg);
  if (Math.abs(d - Math.round(d)) > 1e-9) return null;
  const a = Math.round(d);
  const ref = a <= 90 ? a : a <= 180 ? 180 - a : a <= 270 ? a - 180 : 360 - a;
  const row = EXACT[ref];
  if (!row) return null;
  const cs = a > 90 && a < 270 ? -1 : 1;
  const sn = a > 180 ? -1 : 1;
  const signed = (s: string, k: number): string => (s === "0" || k > 0 ? s : `−${s}`);
  return { cos: signed(row[0], cs), sin: signed(row[1], sn), tan: row[2] === null ? null : signed(row[2], cs * sn) };
}

/** `deg` as a multiple of π: "π/6", "5π/4", "π", "0"; null when the denominator would be over 12. */
export function piText(deg: number): string | null {
  const num = Math.round(deg * 12);
  if (Math.abs(deg * 12 - num) > 1e-6) return null;
  // deg / 180 = num / 2160
  const f = fraction(num, 2160);
  const [p, q] = f.replace("−", "-").split("/").map(Number);
  if (q !== undefined && q > 12) return null;
  if (p === 0) return "0";
  const sign = p < 0 ? "−" : "";
  const top = Math.abs(p) === 1 ? "π" : `${Math.abs(p)}π`;
  return q === undefined ? `${sign}${top}` : `${sign}${top}/${q}`;
}

/** 'π/6', '3pi/4', '-π', '2.1' or 2.1 as degrees. */
export function radiansToDegrees(v: unknown): number {
  if (typeof v === "number") {
    if (!Number.isFinite(v)) throw new Error("radians must be a number like 2.1 or text like 'π/6'");
    return (v * 180) / Math.PI;
  }
  const s = String(v).trim().toLowerCase().replace(/\s+/g, "").replace(/[−–]/g, "-").replace(/pi/g, "π");
  const mt = /^(-?)(\d*\.?\d*)\*?π(?:\/(\d+(?:\.\d+)?))?$/.exec(s);
  if (mt) {
    const k = mt[2] === "" ? 1 : Number(mt[2]);
    const d = mt[3] === undefined ? 1 : Number(mt[3]);
    if (!Number.isFinite(k) || !(d > 0)) throw new Error(`cannot read radians "${String(v)}": write it like 'π/6' or '3pi/4'`);
    return (mt[1] ? -1 : 1) * k * 180 / d;
  }
  const n = Number(s);
  if (s !== "" && Number.isFinite(n)) return (n * 180) / Math.PI;
  throw new Error(`cannot read radians "${String(v)}": write it like 'π/6', '3pi/4' or a number like 2.1`);
}

const SPECIAL = [0, 30, 45, 60, 90, 120, 135, 150, 180, 210, 225, 240, 270, 300, 315, 330];

export function unitCircle(kit: Kit, raw: unknown = {}): string {
  // unitCircle(30) reads as 30 degrees.
  if (typeof raw === "number") raw = { degrees: raw };
  const o = options(raw, "kit.unitCircle", KEYS, LIKE);
  const radRaw = pick(o, "radians", "rad");
  const degRaw = pick(o, "degrees", "deg", "angle", "theta");
  if (radRaw !== undefined && degRaw !== undefined) throw new Error("give θ in degrees or in radians, not both: {degrees: 30} or {radians: 'π/6'}");
  let deg = radRaw !== undefined ? radiansToDegrees(radRaw) : degRaw === undefined ? 30 : finite(degRaw, "degrees", "30");
  if (Math.abs(deg - Math.round(deg)) < 1e-7) deg = Math.round(deg);
  if (Math.abs(deg) > 720) throw new Error(`θ = ${fmt(deg)}° is more than two turns: use an angle between −720° and 720°`);
  const inRadians = radRaw !== undefined || o.unit === "radians";
  const d = norm(deg);
  const th = (d * Math.PI) / 180;
  const [cv, sv] = [Math.cos(th), Math.sin(th)];
  const cosV = Math.abs(cv) < 1e-12 ? 0 : cv;
  const sinV = Math.abs(sv) < 1e-12 ? 0 : sv;
  const exact = exactTrig(deg);
  const tanUndefined = Math.abs(cosV) < 1e-12;
  const showTan = Boolean(o.tan);
  const special = Boolean(o.special);
  const signs = Boolean(pick(o, "signs", "astc", "quadrants"));
  const place = o as Place;

  const angleText = (a: number): string => {
    const pi = piText(a);
    return inRadians ? (pi ?? `${fmt((a * Math.PI) / 180, 3)}`) : `${fmt(a, 1)}°`;
  };
  const value = (ex: string | undefined, v: number): string => {
    const dec = fmt(v, 3);
    if (ex === undefined) return Math.abs(v - Number(v.toFixed(3))) < 1e-12 ? dec : `≈ ${dec}`;
    return ex.includes("√") ? `${ex} ≈ ${dec}` : ex.includes("/") ? `${ex} = ${dec}` : ex;
  };
  const tanV = tanUndefined ? NaN : sinV / cosV;

  return kit.add("unitCircle", [raw], place, 1.6, (r) => {
    const m = kit.measure;
    // The legend: θ, then cos, sin (and tan) with their values.
    const thetaRow = inRadians && piText(deg) !== null ? `θ = ${piText(deg)} = ${fmt(deg, 1)}°` : `θ = ${angleText(deg)}${piText(deg) ? ` = ${piText(deg)}` : ""}`;
    const rows: { s: string; color: string }[] = [
      { s: thetaRow, color: COLORS.ink },
      { s: `cos θ ${eq(value(exact?.cos, cosV))}`, color: COLORS.blue },
      { s: `sin θ ${eq(value(exact?.sin, sinV))}`, color: COLORS.red },
    ];
    if (showTan) rows.push({ s: tanUndefined ? "tan θ is undefined (cos θ = 0)" : `tan θ ${eq(value(exact?.tan ?? undefined, tanV))}`, color: COLORS.green });
    const probe = rows.map((row) => kit.text(m, row.s, 0, 0, { size: 26, weight: 700 }));
    const legendW = Math.max(...probe.map((t) => t.rect.w));
    const rowH = 26 * 1.5;
    const GAP = 36;
    // Room round the circle for the rim labels and axis names; the tangent line may run above or below.
    const pad = special ? 74 : 46;
    const tanReach = showTan && !tanUndefined ? Math.min(2.4, Math.abs(tanV)) : 1;
    const upK = Math.max(1, tanV > 0 ? tanReach : 1);
    const downK = Math.max(1, tanV < 0 ? tanReach : 1);
    const R = Math.max(60, Math.min((r.h - 2 * pad) / (upK + downK), (r.w - legendW - GAP - 2 * pad) / 2, 230));
    const cy = r.y + (r.h - R * (upK + downK)) / 2 + R * upK;
    const blockW = 2 * R + 2 * pad + GAP + legendW;
    const cx = r.x + (r.w - blockW) / 2 + pad + R;
    const P = (x: number, y: number): Pt => [cx + x * R, cy - y * R];
    const point = P(cosV, sinV);
    const foot = P(cosV, 0);
    const texts: TextBox[] = [];
    const taken: Rect[] = [];
    const put = (t: TextBox): TextBox => { texts.push(t); taken.push(t.rect); return t; };
    const lx = cx + R + pad + GAP;
    const ly = cy - (rows.length * rowH) / 2;
    const legend = rows.map((row, i) => put(kit.text(m, row.s, lx, ly + rowH * (i + 0.5), { size: 26, weight: 700, color: row.color, align: "left", max: r.w })));

    // Axis ends: 1 and −1 on each axis, x and y at the arrow tips.
    const axisLabels = [
      kit.text(m, "1", P(1, 0)[0] + 12, P(1, 0)[1] + 18, { size: 20, weight: 600, color: COLORS.grey, align: "left" }),
      kit.text(m, "−1", P(-1, 0)[0] - 12, P(-1, 0)[1] + 18, { size: 20, weight: 600, color: COLORS.grey, align: "right" }),
      kit.text(m, "1", P(0, 1)[0] - 10, P(0, 1)[1] - 16, { size: 20, weight: 600, color: COLORS.grey, align: "right" }),
      kit.text(m, "−1", P(0, -1)[0] - 10, P(0, -1)[1] + 16, { size: 20, weight: 600, color: COLORS.grey, align: "right" }),
    ];

    // Whether a text box touches the circle's rim.
    const rim64 = ring(cx, cy, R, 96);
    const onRim = (b: Rect): boolean => rim64.some((q, i) => segHits(q, rim64[(i + 1) % rim64.length], b, 5));
    // The point's coordinates, outside the circle along its radius, pushed out until clear of the rim.
    const coords = `(${exact ? exact.cos : fmt(cosV, 2)}, ${exact ? exact.sin : fmt(sinV, 2)})`;
    const pProbe = kit.text(m, coords, 0, 0, { size: 24, weight: 700 });
    const out = 16 + (pProbe.rect.w / 2) * Math.abs(cv) + (pProbe.rect.h / 2) * Math.abs(sv);
    const coordAt = (k: number, dx = 0): TextBox => kit.text(m, coords, point[0] + cv * k + dx, point[1] - sv * k, { size: 24, weight: 700, color: COLORS.ink });
    // With tan drawn, its line x = 1 is in the way too: try each distance as it is, then moved to either side of it.
    const tanX = cx + R;
    const onTan = (b: Rect): boolean => showTan && b.x < tanX + 8 && b.x + b.w > tanX - 8;
    const tries: TextBox[] = [];
    for (let k = out; k <= out + 120; k += 8) {
      const t0 = coordAt(k);
      tries.push(t0);
      if (onTan(t0.rect)) tries.push(coordAt(k, tanX + 12 - t0.rect.x), coordAt(k, tanX - 12 - (t0.rect.x + t0.rect.w)));
    }
    const pt = tries.find((t) => !onRim(t.rect) && !onTan(t.rect) && !segHits([cx, cy], point, t.rect, 4)) ?? tries[0];
    // Far from the point, a thin line joins them.
    const gapTo = Math.hypot(Math.max(pt.rect.x - point[0], 0, point[0] - pt.rect.x - pt.rect.w), Math.max(pt.rect.y - point[1], 0, point[1] - pt.rect.y - pt.rect.h));
    const coordCallout: Pt[] | null = gapTo > 30 ? [edgeOf(pt.rect, point), point] : null;
    put(pt);

    // cos θ along the axis, sin θ straight up or down to the point: each named beside its line.
    const anchors: Record<string, Pt> = {
      origin: [cx, cy], point, cos: [(cx + foot[0]) / 2, cy], sin: [foot[0], (cy + point[1]) / 2], radius: [(cx + point[0]) / 2, (cy + point[1]) / 2],
      quadrant1: P(0.55, 0.55), quadrant2: P(-0.55, 0.55), quadrant3: P(-0.55, -0.55), quadrant4: P(0.55, -0.55),
    };
    const lineLabels: TextBox[] = [];
    let sinCallout: Pt[] | null = null;
    // θ's arc, from +x round to the radius (clockwise for a negative angle).
    const arcR = Math.min(R * 0.24, 46);
    const sweep = deg >= 0 ? Math.max(d, deg === 0 ? 0 : d) : -norm(-deg);
    if (Math.abs(cosV) > 0.08) {
      const below = sinV >= 0 ? 1 : -1;
      // Clear of the θ arc: pushed along the axis past it when the cos line is short.
      const w = kit.text(m, "cos θ", 0, 0, { size: 24, weight: 700 }).rect.w;
      let x = anchors.cos[0];
      const near = arcR + w / 2 + 6;
      if (Math.abs(x - cx) < near) x = cx + Math.sign(cosV) * near;
      lineLabels.push(put(kit.text(m, "cos θ", x, cy + below * 24, { size: 24, weight: 700, color: COLORS.blue })));
    }
    if (Math.abs(sinV) > 0.08) {
      // Outside the triangle, else inside it; left out when neither clears the radius and the tangent line
      // (the legend still gives sin θ in red).
      const t = kit.text(m, "sin θ", 0, 0, { size: 24, weight: 700 });
      const out = cosV >= 0 ? 1 : -1;
      const tanLine: [Pt, Pt] = [P(1, -2.5), P(1, 2.5)];
      const clear = (c: TextBox): boolean => !segHits([cx, cy], point, c.rect, 4) && !(showTan && segHits(tanLine[0], tanLine[1], c.rect, 4))
        && !onRim(c.rect) && !segHits([cx, cy], foot, c.rect, 2)
        && !taken.some((u) => u.x < c.rect.x + c.rect.w && c.rect.x < u.x + u.w && u.y < c.rect.y + c.rect.h && c.rect.y < u.y + u.h);
      const beside = [out, -out].map((side) => kit.text(m, "sin θ", foot[0] + side * (t.rect.w / 2 + 12), anchors.sin[1], { size: 24, weight: 700, color: COLORS.red }));
      let spot = beside.find(clear);
      if (!spot) {
        // A callout outside the circle, level with the sin line's middle, with a thin line back to it.
        const edge = cx + out * (R + (showTan && out > 0 ? 64 : 18));
        const tries = [0, -34, 34, -68, 68].map((dy) => kit.text(m, "sin θ", edge, anchors.sin[1] + dy, { size: 24, weight: 700, color: COLORS.red, align: out > 0 ? "left" : "right" }));
        spot = tries.find(clear);
        if (spot) {
          const r0 = spot.rect;
          sinCallout = [[out > 0 ? r0.x - 4 : r0.x + r0.w + 4, r0.y + r0.h / 2], anchors.sin];
        }
      }
      if (spot) lineLabels.push(put(spot));
    }

    // θ: an arc from +x round to the radius; its name in the middle of the turn.
    const arcPts: Pt[] = Array.from({ length: 49 }, (_, i): Pt => {
      const a = ((sweep * i) / 48) * (Math.PI / 180);
      return [cx + arcR * Math.cos(a), cy - arcR * Math.sin(a)];
    });
    const midA = ((sweep / 2) * Math.PI) / 180;
    anchors.angle = arcPts[24];
    if (Math.abs(sweep) >= 12) {
      const reach = arcR + 20;
      put(kit.text(m, "θ", cx + reach * Math.cos(midA), cy - reach * Math.sin(midA), { size: 26, weight: 700, color: COLORS.ink }));
    }

    // tan θ: the radius carried on to the tangent line x = 1, the segment from (1, 0) up (or down) to it.
    let tanSeg: Pt[] | null = null;
    let ray: Pt[] | null = null;
    if (showTan && !tanUndefined) {
      const shown = Math.max(-tanReach, Math.min(tanReach, tanV));
      tanSeg = [P(1, 0), P(1, shown)];
      // The line through the origin and the point meets x = 1 at (1, tan θ); cos < 0 extends it backwards.
      // The line from the point through the origin (when cos θ < 0) to where it meets x = 1, at (1, tan θ).
      ray = [point, Math.abs(tanV) > tanReach ? P(shown / tanV, shown) : P(1, shown)];
      anchors.tan = [tanSeg[0][0], (tanSeg[0][1] + tanSeg[1][1]) / 2];
      lineLabels.push(put(kit.text(m, "tan θ", tanSeg[0][0] + 12, anchors.tan[1], { size: 24, weight: 700, color: COLORS.green, align: "left" })));
    }

    // Special angles: a dot at each on the rim and its angle just outside.
    const rim: { at: Pt; t: TextBox }[] = [];
    if (special) {
      for (const a of SPECIAL) {
        const ar = (a * Math.PI) / 180;
        const at = P(Math.cos(ar), Math.sin(ar));
        const s = inRadians ? (piText(a) ?? "") : `${a}°`;
        const probeT = kit.text(m, s, 0, 0, { size: 18, weight: 600 });
        const k = 12 + (probeT.rect.w / 2) * Math.abs(Math.cos(ar)) + (probeT.rect.h / 2) * Math.abs(Math.sin(ar));
        // On the axes, the label steps off the axis line: up for 0 and 180, right for 90 and 270.
        const [dx, dy] = a % 180 === 0 ? [0, -16] : a % 90 === 0 ? [probeT.rect.w / 2 + 6, 0] : [0, 0];
        const t = kit.text(m, s, at[0] + k * Math.cos(ar) + dx, at[1] - k * Math.sin(ar) + dy, { size: 18, weight: 600, color: COLORS.grey });
        if (taken.some((u) => u.x < t.rect.x + t.rect.w && t.rect.x < u.x + u.w && u.y < t.rect.y + t.rect.h && t.rect.y < u.y + u.h)) continue;
        // A rim label a callout line runs through gives way (θ itself is in the legend).
        if ([coordCallout, sinCallout].some((cl) => cl && segHits(cl[0], cl[1], t.rect, 3))) continue;
        rim.push({ at, t });
        anchors[`at${a}`] = at;
      }
      texts.push(...rim.map((x) => x.t));
    }
    // The signs: which ratios are positive in each quadrant.
    const quad: TextBox[] = [];
    if (signs) {
      const words = ["All +", "Sin +", "Tan +", "Cos +"];
      words.forEach((w, q) => {
        // In the middle of the quadrant, unless the radius runs there: then turned away from it.
        let a = q * 90 + 45;
        const off = ((d - a + 540) % 360) - 180;
        if (Math.abs(off) < 28) a -= Math.sign(off || 1) * 24;
        const ar = (a * Math.PI) / 180;
        const t = kit.text(m, w, ...P(0.62 * Math.cos(ar), 0.62 * Math.sin(ar)), { size: 22, weight: 700, color: COLORS.purple });
        quad.push(put(t));
      });
    }
    const tickKept = special ? [] : axisLabels.filter((t) => !taken.some((u) => u.x < t.rect.x + t.rect.w && t.rect.x < u.x + u.w && u.y < t.rect.y + t.rect.h && t.rect.y < u.y + u.h));
    texts.push(...tickKept);

    // An open diagram: notes may sit inside the circle's empty quadrants, clear of its lines.
    const circle = ring(cx, cy, R, 64);
    const strokes: Pt[][] = [
      [...circle, circle[0]],
      [[cx - R - 30, cy], [cx + R + 34, cy]], [[cx, cy + R + 30], [cx, cy - R - 34]],
      [[cx, cy], point], [foot, point], arcPts, ...(sinCallout ? [sinCallout] : []), ...(coordCallout ? [coordCallout] : []),
      ...(tanSeg && ray ? [tanSeg, ray, [[tanSeg[0][0], cy - R * 1.02], [tanSeg[0][0], cy + R * 1.02]] as Pt[]] : []),
    ];
    return {
      bounds: union([{ x: cx - R - 20, y: cy - R - 20, w: 2 * R + 40, h: 2 * R + 40 }, ...texts.map((t) => t.rect), ...(tanSeg ? [{ x: tanSeg[1][0], y: Math.min(tanSeg[0][1], tanSeg[1][1]), w: 1, h: Math.abs(tanSeg[1][1] - tanSeg[0][1]) }] : [])]),
      texts, strokes, anchors,
      draw: (c, p) => {
        const show = (a: number, b: number): number => clamp01((p - a) / (b - a));
        const g = show(0, 0.3);
        c.globalAlpha = g;
        arrowLine(c, [[cx - R - 30, cy], [cx + R + 34, cy]], COLORS.ink, 2.5, 12);
        arrowLine(c, [[cx, cy + R + 30], [cx, cy - R - 34]], COLORS.ink, 2.5, 12);
        for (const t of tickKept) drawLabel(c, t, g);
        c.globalAlpha = 1;
        c.beginPath();
        c.arc(cx, cy, R, 0, -Math.PI * 2 * show(0, 0.35), true);
        c.strokeStyle = COLORS.ink;
        c.lineWidth = 3;
        c.stroke();
        const sp = show(0.3, 0.5);
        if (special && sp > 0) for (const x of rim) { dot(c, x.at, 4.5, COLORS.grey); drawLabel(c, x.t, sp); }
        if (signs) for (const t of quad) drawLabel(c, t, sp);
        const rp = show(0.35, 0.55);
        if (rp > 0) {
          line(c, partial([[cx, cy], point], rp), COLORS.ink, 3.5);
          line(c, partial(arcPts, rp), COLORS.ink, 2.5);
        }
        const q = show(0.55, 0.8);
        if (q > 0) {
          if (ray && tanSeg) {
            dashed(c, partial(ray, q), COLORS.green, 2);
            line(c, [[tanSeg[0][0], cy - R * 1.02], [tanSeg[0][0], cy + R * 1.02]].map((pt) => pt as Pt), COLORS.rule, 2);
            line(c, partial(tanSeg, q), COLORS.green, 6);
          }
          line(c, partial([[cx, cy], foot], q), COLORS.blue, 7);
          line(c, partial([foot, point], q), COLORS.red, 5);
          dot(c, point, 8 * q, COLORS.ink);
        }
        if (sinCallout) line(c, partial(sinCallout, show(0.6, 1)), COLORS.grey, 2);
        if (coordCallout) line(c, partial(coordCallout, show(0.6, 1)), COLORS.grey, 2);
        for (const t of [...legend, ...lineLabels]) drawLabel(c, t, show(0.6, 1));
        for (const t of texts) if (!legend.includes(t) && !lineLabels.includes(t) && !rim.some((x) => x.t === t) && !quad.includes(t) && !tickKept.includes(t)) drawLabel(c, t, show(0.6, 1));
      },
    };
  }, "full");
}

/** Where a line from the middle of `r` toward `to` leaves it, 4 px out. */
function edgeOf(r: Rect, to: Pt): Pt {
  const [cx, cy] = [r.x + r.w / 2, r.y + r.h / 2];
  const [dx, dy] = [to[0] - cx, to[1] - cy];
  const k = Math.min((r.w / 2 + 4) / (Math.abs(dx) || 1e-9), (r.h / 2 + 4) / (Math.abs(dy) || 1e-9), 1);
  return [cx + dx * k, cy + dy * k];
}

/** "≈ 0.643" stays as it is; anything else gets "= " in front. */
const eq = (s: string): string => (s.startsWith("≈") ? s : `= ${s}`);

export const asset: Asset2d = {
  card,
  build: unitCircle,
  gallery: [
    "kit.unitCircle({degrees: 135, tan: true, signs: true})",
    "kit.unitCircle({radians: '7π/6', special: true})",
    "kit.unitCircle({degrees: 40, tan: true, slot: 'left-half'})",
    "kit.unitCircle({degrees: 300, special: true, signs: true})",
    "const u = kit.unitCircle({degrees: 60}); kit.leader('cos 60° = 1/2', u + '.cos'); kit.leader('radius 1', u + '.radius'); kit.leader('(cos θ, sin θ)', u + '.point')",
  ],
};
