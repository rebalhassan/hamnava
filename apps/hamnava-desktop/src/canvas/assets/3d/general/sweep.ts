// A sweep: a round tube through points whose radius can change along the way, with rounded ends: blood
// vessels, axons, intestines, roots, tentacles, horns. One indexed mesh (rings joined without a seam, a
// pole vertex at each tip) so it is a closed solid with smooth normals. Frames are carried along the
// curve by parallel transport, so the tube never twists or flips on bends.
import * as THREE from "three";
import type { Kit3D, Place, Vec3 } from "../../../kit3d/kit3d";
import type { Asset3d } from "../../asset3d";

const SIDES = 24; // default vertices around each ring
const CAP_RINGS = 8; // rings in each rounded end, besides its pole

const finite3 = (v: unknown): v is Vec3 => Array.isArray(v) && v.length === 3 && v.every((n) => Number.isFinite(n));

/** The tube's radius at curve parameter u (0..1): linear between the radii given at the points. */
function radiusAt(radii: number[], u: number): number {
  const f = u * (radii.length - 1), i = Math.min(Math.floor(f), radii.length - 2);
  return radii[i] + (radii[i + 1] - radii[i]) * (f - i);
}

/** A closed tapered tube along `points`; `radii` has one radius per point; `sides` vertices per ring (fewer for thin tubes). */
export function sweepGeometry(points: Vec3[], radii: number[], segments: number, sides = SIDES): THREE.BufferGeometry {
  const curve = new THREE.CatmullRomCurve3(points.map((p) => new THREE.Vector3(...p)), false, "centripetal");
  // Rings as centre, tangent, normal, radius. Body rings first, then the caps are added at both ends.
  const body: { c: THREE.Vector3; t: THREE.Vector3; n: THREE.Vector3; r: number }[] = [];
  let n = new THREE.Vector3();
  for (let i = 0; i <= segments; i++) {
    const u = i / segments;
    const t = curve.getTangent(u).normalize();
    if (i === 0) {
      const pick = Math.abs(t.x) < 0.9 ? new THREE.Vector3(1, 0, 0) : new THREE.Vector3(0, 1, 0);
      n = pick.sub(t.clone().multiplyScalar(pick.dot(t))).normalize();
    } else {
      n = n.clone().applyQuaternion(new THREE.Quaternion().setFromUnitVectors(body[i - 1].t, t));
      n.sub(t.clone().multiplyScalar(n.dot(t))).normalize(); // keep it square to the tangent
    }
    body.push({ c: curve.getPoint(u), t, n, r: radiusAt(radii, u) });
  }
  const first = body[0], last = body[body.length - 1];
  const cap = (end: typeof first, dir: number, k: number) => {
    const a = (k / CAP_RINGS) * (Math.PI / 2);
    return { ...end, c: end.c.clone().addScaledVector(end.t, dir * end.r * Math.sin(a)), r: end.r * Math.cos(a) };
  };
  const rings = [
    ...Array.from({ length: CAP_RINGS - 1 }, (_, k) => cap(first, -1, CAP_RINGS - 1 - k)),
    ...body,
    ...Array.from({ length: CAP_RINGS - 1 }, (_, k) => cap(last, 1, k + 1)),
  ];

  const pos: number[] = [];
  const index: number[] = [];
  const startPole = 0;
  pos.push(...first.c.clone().addScaledVector(first.t, -first.r).toArray());
  for (const ring of rings) {
    const b = new THREE.Vector3().crossVectors(ring.t, ring.n);
    for (let j = 0; j < sides; j++) {
      const a = (j / sides) * Math.PI * 2;
      const p = ring.c.clone().addScaledVector(ring.n, ring.r * Math.cos(a)).addScaledVector(b, ring.r * Math.sin(a));
      pos.push(p.x, p.y, p.z);
    }
  }
  const endPole = pos.length / 3;
  pos.push(...last.c.clone().addScaledVector(last.t, last.r).toArray());

  const v = (ring: number, j: number) => 1 + ring * sides + (j % sides);
  // Winding (a, d, b), (d, c, b) faces outward: the ring runs anticlockwise about the tangent.
  for (let j = 0; j < sides; j++) index.push(startPole, v(0, j + 1), v(0, j));
  for (let i = 0; i < rings.length - 1; i++) {
    for (let j = 0; j < sides; j++) {
      const a = v(i, j), b = v(i + 1, j), c = v(i + 1, j + 1), d = v(i, j + 1);
      index.push(a, d, b, d, c, b);
    }
  }
  const lastRing = rings.length - 1;
  for (let j = 0; j < sides; j++) index.push(v(lastRing, j), v(lastRing, j + 1), endPole);

  const geo = new THREE.BufferGeometry();
  geo.setAttribute("position", new THREE.Float32BufferAttribute(pos, 3));
  geo.setIndex(index);
  geo.computeVertexNormals();
  return geo;
}

function build(kit: Kit3D, o: Place & { points?: Vec3[]; radius?: number | number[]; segments?: number } = {}): string {
  const points = o.points;
  if (!Array.isArray(points) || points.length < 2 || !points.every(finite3)) throw new Error("sweep needs points: at least two [x, y, z] in metres");
  const radius = o.radius ?? 0.01;
  const radii = Array.isArray(radius) ? radius : points.map(() => radius);
  if (radii.length !== points.length) throw new Error(`sweep radius: give one number, or one per point (${points.length})`);
  if (!radii.every((r) => typeof r === "number" && Number.isFinite(r) && r > 0)) throw new Error("sweep radius values must be positive numbers of metres");
  const segments = Math.round(Math.min(Math.max(o.segments ?? 32 * (points.length - 1), 8), 400));
  const geo = sweepGeometry(points, radii, segments);
  return kit.mesh(geo, o, { anchors: { start: points[0], end: points[points.length - 1], mid: points[Math.floor(points.length / 2)] } });
}

export const asset: Asset3d = {
  card: {
    id: "sweep", mode: "3d", kind: "part", domain: "general", call: "kit3d.sweep",
    summary: "A round tube through points that can taper along the way, with rounded ends: vessels, axons, intestine, roots.",
    aliases: ["tapered tube", "blood vessel", "artery", "axon", "intestine", "root", "tentacle", "horn"],
    answers: ["show a blood vessel", "draw a nerve fibre", "make a curved tapering root"],
    anchors: [{ name: "start", note: "first point" }, { name: "mid", note: "middle point" }, { name: "end", note: "last point" }],
    params: [
      { name: "points", note: "[[x, y, z], ...] metres; a smooth curve passes through them" },
      { name: "radius", note: "metres: one number, or one per point to taper", default: "0.01" },
      { name: "segments", note: "rings along the curve", range: [8, 400], default: "32 per span" },
      { name: "id, at, rotate, parent, material, color, explode, xray, anchors", note: "placement: metres, degrees, a material preset name" },
    ],
    facts: "A closed solid. Each end is rounded and reaches one radius past its point. Keep the radius below the bend radius or the tube folds into itself.",
    example: "kit3d.sweep({id: 'vessel', points: [[0, 0, 0], [0.04, 0.03, 0], [0.08, 0.02, 0.02], [0.12, 0.05, 0.01]], radius: [0.008, 0.006, 0.005, 0.003], material: {preset: 'paint', color: '#b03a48'}})",
  },
  build,
  gallery: [
    "kit3d.sweep({id: 'straight', points: [[0, 0, 0], [0, 0.2, 0]], radius: 0.01})",
    "kit3d.sweep({id: 'coil', points: Array.from({length: 13}, (_, i) => [0.05 * Math.cos(i), i * 0.01, 0.05 * Math.sin(i)]), radius: 0.006, segments: 400})",
  ],
};
