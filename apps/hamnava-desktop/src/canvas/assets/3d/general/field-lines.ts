// Electric field lines of point charges: lines are traced with RK4 along the unit field direction of
// E = sum q r / |r|^3, from a Fibonacci sphere of seeds around each positive charge, until they reach a negative
// charge, leave the span box or run too long. Each line is a thin closed tube; charges are red (+) and blue (-) balls.
import * as THREE from "three";
import { mergeGeometries } from "three/addons/utils/BufferGeometryUtils.js";
import type { Kit3D, Place, Vec3 } from "../../../kit3d/kit3d";
import type { Asset3d } from "../../asset3d";
import { sweepGeometry } from "./sweep";

interface Charge { at: Vec3; q: number }

const finite3 = (v: unknown): v is Vec3 => Array.isArray(v) && v.length === 3 && v.every((n) => typeof n === "number" && Number.isFinite(n));

function field(charges: Charge[], p: Vec3): Vec3 {
  const e: Vec3 = [0, 0, 0];
  for (const c of charges) {
    const d: Vec3 = [p[0] - c.at[0], p[1] - c.at[1], p[2] - c.at[2]];
    const r2 = d[0] * d[0] + d[1] * d[1] + d[2] * d[2] + 1e-18;
    const k = c.q / (r2 * Math.sqrt(r2));
    e[0] += k * d[0]; e[1] += k * d[1]; e[2] += k * d[2];
  }
  return e;
}

/** `n` roughly even unit directions (Fibonacci sphere). */
export function fibonacciSphere(n: number): Vec3[] {
  const golden = Math.PI * (3 - Math.sqrt(5));
  return Array.from({ length: n }, (_, i) => {
    const y = n === 1 ? 1 : 1 - (2 * i) / (n - 1), r = Math.sqrt(Math.max(0, 1 - y * y));
    return [Math.cos(golden * i) * r, y, Math.sin(golden * i) * r] as Vec3;
  });
}

/**
 * Traces the field lines. Seeds sit `seedRadius` from each positive charge (from each negative charge, following
 * the field backwards, when none is positive). A line ends within `hitRadius` of an opposite charge, outside the
 * box of half-width `span` about the origin, or after `maxSteps` steps of length `step`.
 */
export function traceFieldLines(charges: Charge[], o: { perUnit: number; span: number; step: number; seedRadius: number; hitRadius: number; maxSteps: number }): Vec3[][] {
  const positive = charges.filter((c) => c.q > 0);
  const sign = positive.length > 0 ? 1 : -1; // follow E, or -E when seeding from negatives
  const sources = positive.length > 0 ? positive : charges.filter((c) => c.q < 0);
  const sinks = charges.filter((c) => c.q * sign < 0);
  const dirAt = (p: Vec3): Vec3 | null => {
    const e = field(charges, p), m = Math.hypot(...e);
    return m < 1e-300 || !Number.isFinite(m) ? null : [(sign * e[0]) / m, (sign * e[1]) / m, (sign * e[2]) / m];
  };
  const lines: Vec3[][] = [];
  for (const src of sources) {
    const count = Math.max(1, Math.round(o.perUnit * Math.abs(src.q)));
    for (const d of fibonacciSphere(count)) {
      let p: Vec3 = [src.at[0] + d[0] * o.seedRadius, src.at[1] + d[1] * o.seedRadius, src.at[2] + d[2] * o.seedRadius];
      const line: Vec3[] = [p];
      for (let s = 0; s < o.maxSteps; s++) {
        const add = (a: Vec3, b: Vec3, k: number): Vec3 => [a[0] + b[0] * k, a[1] + b[1] * k, a[2] + b[2] * k];
        const k1 = dirAt(p); if (!k1) break;
        const k2 = dirAt(add(p, k1, o.step / 2)); if (!k2) break;
        const k3 = dirAt(add(p, k2, o.step / 2)); if (!k3) break;
        const k4 = dirAt(add(p, k3, o.step)); if (!k4) break;
        p = [0, 1, 2].map((i) => p[i] + (o.step / 6) * (k1[i] + 2 * k2[i] + 2 * k3[i] + k4[i])) as Vec3;
        line.push(p);
        if (sinks.some((c) => Math.hypot(p[0] - c.at[0], p[1] - c.at[1], p[2] - c.at[2]) < o.hitRadius)) break;
        if (p.some((x) => Math.abs(x) > o.span)) break;
      }
      if (line.length >= 3) lines.push(line);
    }
  }
  return lines;
}

function build(kit: Kit3D, o: Place & { charges?: { at: Vec3; q: number }[]; lines?: number; radius?: number; span?: number } = {}): string {
  const charges = o.charges;
  if (!Array.isArray(charges) || charges.length === 0 || !charges.every((c) => c && finite3(c.at) && typeof c.q === "number" && Number.isFinite(c.q) && c.q !== 0)) {
    throw new Error("fieldLines needs charges: [{at: [x, y, z], q: 1}, {at: [x, y, z], q: -1}] with nonzero q and positions in metres");
  }
  const reach = Math.max(...charges.flatMap((c) => c.at.map(Math.abs)), 0.05);
  const span = kit.value(o.span, 3 * reach);
  if (!(span > reach)) throw new Error(`fieldLines span must be a half-width in metres larger than every charge position (${reach})`);
  const perUnit = Math.round(kit.value(o.lines, 8));
  if (perUnit < 1 || perUnit > 40) throw new Error("fieldLines lines is lines per unit charge, from 1 to 40");
  const ballR = 0.025 * span;
  const tubeR = kit.value(o.radius, 0.0025 * span);
  if (!(tubeR > 0)) throw new Error("fieldLines radius must be a positive number of metres");
  const group = kit.group({ ...o, anchors: { ...Object.fromEntries(charges.map((c, i) => [`charge${i}`, c.at])), ...o.anchors } });

  const traced = traceFieldLines(charges, { perUnit, span, step: span / 300, seedRadius: ballR * 1.3, hitRadius: ballR * 1.4, maxSteps: 1500 });
  const tubes = traced.map((line) => {
    const keep = Math.max(1, Math.ceil((line.length - 1) / 36)); // thin the points; the spline smooths between
    const pts = line.filter((_, i) => i % keep === 0 || i === line.length - 1);
    return sweepGeometry(pts, pts.map(() => tubeR), (pts.length - 1) * 2, 8); // hair-thin: 8 sides are enough
  });
  if (tubes.length > 0) kit.mesh(mergeGeometries(tubes, false), { id: `${group}_lines`, parent: group, material: { preset: "paint", color: "#ffd24a" } });

  for (const [sign, color, name] of [[1, "#e03030", "plus"], [-1, "#3070e0", "minus"]] as const) {
    const balls = charges.filter((c) => Math.sign(c.q) === sign).map((c) => {
      const g = new THREE.SphereGeometry(ballR * Math.min(1.6, Math.max(1, Math.sqrt(Math.abs(c.q)))), 24, 16);
      g.deleteAttribute("uv");
      g.translate(...c.at);
      return g;
    });
    if (balls.length > 0) kit.mesh(mergeGeometries(balls, false), { id: `${group}_${name}`, parent: group, material: { preset: "paint", color } });
  }
  return group;
}

export const asset: Asset3d = {
  card: {
    id: "field-lines", mode: "3d", kind: "part", domain: "physics", call: "kit3d.fieldLines",
    summary: "Electric field lines of point charges as thin tubes from + to -, with red and blue charge balls.",
    aliases: ["electric field", "dipole field", "point charges", "lines of force"],
    answers: ["show the field of a dipole", "draw electric field lines between two charges"],
    anchors: [{ name: "charge0", note: "first charge (charge1, charge2 ... in list order)" }],
    params: [
      { name: "charges", note: "[{at: [x, y, z], q}] metres, q in any unit (sign and relative size matter)" },
      { name: "lines", note: "field lines per unit charge", range: [1, 40], default: "8" },
      { name: "radius", note: "line thickness, metres", default: "0.0025 * span" },
      { name: "span", note: "half-width of the box lines stay in, metres", default: "3 * farthest charge" },
      { name: "id, at, rotate, parent, explode, xray, anchors", note: "placement: metres, degrees" },
    ],
    facts: "Lines follow E = sum q r / |r|^3: they leave + and end on -, never cross,. With only negative charges the lines run out from them to the box edge.",
    example: "kit3d.fieldLines({id: 'dipole', charges: [{at: [-0.15, 0, 0], q: 1}, {at: [0.15, 0, 0], q: -1}]})",
  },
  build,
  gallery: [
    "kit3d.fieldLines({id: 'point', charges: [{at: [0, 0, 0], q: 1}], span: 0.5, lines: 20})",
    "kit3d.fieldLines({id: 'pair', charges: [{at: [-0.2, 0, 0], q: 1}, {at: [0.2, 0, 0], q: 1}]})",
    "kit3d.fieldLines({id: 'uneven', charges: [{at: [-0.2, 0, 0], q: 2}, {at: [0.2, 0, 0], q: -1}], lines: 6})",
  ],
};
