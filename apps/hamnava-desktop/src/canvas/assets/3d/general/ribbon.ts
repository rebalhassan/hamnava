// A ribbon: a flat rectangular bar swept along a smooth curve, for protein beta strands (with an arrowhead) and
// alpha-helix cartoons. Frames travel along the curve by parallel transport (as in sweep.ts); the ends are
// closed with flat caps. An arrowhead steps out to 1.8 * width at 90% of the length and narrows to a point.
import * as THREE from "three";
import type { Kit3D, Place, Vec3 } from "../../../kit3d/kit3d";
import type { Asset3d } from "../../asset3d";

const finite3 = (v: unknown): v is Vec3 => Array.isArray(v) && v.length === 3 && v.every((n) => typeof n === "number" && Number.isFinite(n));

/** A closed ribbon solid along `points`; the width at ring i is width * scales[i]. */
export function ribbonGeometry(points: Vec3[], width: number, thickness: number, arrow: boolean, twist: number, segments: number): THREE.BufferGeometry {
  const curve = new THREE.CatmullRomCurve3(points.map((p) => new THREE.Vector3(...p)), false, "centripetal");
  // Rings as arc-length fraction u and width scale; the arrow's shoulder is two rings at the same u.
  const rings: { u: number; w: number }[] = [];
  if (arrow) {
    const body = Math.max(2, Math.round(segments * 0.9)), head = Math.max(3, Math.round(segments * 0.1));
    for (let i = 0; i <= body; i++) rings.push({ u: (0.9 * i) / body, w: 1 });
    for (let k = 0; k <= head; k++) rings.push({ u: 0.9 + (0.1 * k) / head, w: 1.8 * (1 - k / head) });
  } else {
    for (let i = 0; i <= segments; i++) rings.push({ u: i / segments, w: 1 });
  }
  const frames: { c: THREE.Vector3; n: THREE.Vector3; b: THREE.Vector3; w: number }[] = [];
  let n = new THREE.Vector3();
  let prevT = new THREE.Vector3();
  rings.forEach((r, i) => {
    const t = curve.getTangentAt(r.u).normalize();
    if (i === 0) {
      const pick = Math.abs(t.x) < 0.9 ? new THREE.Vector3(1, 0, 0) : new THREE.Vector3(0, 1, 0);
      n = pick.sub(t.clone().multiplyScalar(pick.dot(t))).normalize();
    } else {
      n = n.clone().applyQuaternion(new THREE.Quaternion().setFromUnitVectors(prevT, t));
      n.sub(t.clone().multiplyScalar(n.dot(t))).normalize();
    }
    prevT = t;
    const turned = n.clone().applyAxisAngle(t, twist * r.u);
    frames.push({ c: curve.getPointAt(r.u), n: turned, b: new THREE.Vector3().crossVectors(t, turned), w: r.w * width });
  });

  const corners = (f: (typeof frames)[number]): THREE.Vector3[] => {
    const hw = f.w / 2, ht = thickness / 2;
    // Anticlockwise about the tangent: n runs towards b.
    return [[hw, ht], [-hw, ht], [-hw, -ht], [hw, -ht]].map(([x, y]) => f.c.clone().addScaledVector(f.n, x).addScaledVector(f.b, y));
  };
  const ringCorners = frames.map(corners);
  const pos: number[] = [];
  const index: number[] = [];
  const push = (p: THREE.Vector3): number => { pos.push(p.x, p.y, p.z); return pos.length / 3 - 1; };
  // Each of the four faces has its own vertices so the long edges stay crisp.
  for (let face = 0; face < 4; face++) {
    const first = pos.length / 3;
    for (const rc of ringCorners) { push(rc[face]); push(rc[(face + 1) % 4]); }
    for (let i = 0; i < frames.length - 1; i++) {
      const a = first + 2 * i, d = a + 1, b = a + 2, c = a + 3; // a,d: ring i; b,c: ring i+1
      index.push(a, d, b, d, c, b);
    }
  }
  const cap = (rc: THREE.Vector3[], flip: boolean) => {
    const k = rc.map(push);
    index.push(...(flip ? [k[0], k[2], k[1], k[0], k[3], k[2]] : [k[0], k[1], k[2], k[0], k[2], k[3]]));
  };
  cap(ringCorners[0], true);
  cap(ringCorners[ringCorners.length - 1], false);
  const geo = new THREE.BufferGeometry();
  geo.setAttribute("position", new THREE.Float32BufferAttribute(pos, 3));
  geo.setIndex(index);
  geo.computeVertexNormals();
  return geo;
}

function build(kit: Kit3D, o: Place & { points?: Vec3[]; width?: number; thickness?: number; arrow?: boolean; twist?: number; segments?: number } = {}): string {
  const points = o.points;
  if (!Array.isArray(points) || points.length < 2 || !points.every(finite3)) throw new Error("ribbon needs points: at least two [x, y, z] in metres");
  const width = kit.value(o.width, 0.02), thickness = kit.value(o.thickness, width * 0.2), twist = kit.value(o.twist, 0);
  if (!(width > 0)) throw new Error("ribbon width must be a positive number of metres");
  if (!(thickness > 0)) throw new Error("ribbon thickness must be a positive number of metres");
  const segments = Math.round(Math.min(Math.max(o.segments ?? 16 * (points.length - 1), 10), 400));
  const geo = ribbonGeometry(points, width, thickness, o.arrow === true, (twist * Math.PI) / 180, segments);
  return kit.mesh(geo, o, { anchors: { start: points[0], end: points[points.length - 1] } });
}

export const asset: Asset3d = {
  card: {
    id: "ribbon", mode: "3d", kind: "part", domain: "biology", call: "kit3d.ribbon",
    summary: "A flat ribbon along a curve, optional arrowhead: protein beta strands and alpha-helix cartoons.",
    aliases: ["beta strand", "alpha helix ribbon", "protein cartoon", "ribbon diagram"],
    answers: ["draw a beta strand arrow", "make an alpha helix cartoon"],
    anchors: [{ name: "start", note: "first point" }, { name: "end", note: "last point (the arrow tip)" }],
    params: [
      { name: "points", note: "[[x, y, z], ...] metres; a smooth curve passes through them" },
      { name: "width", note: "metres", default: "0.02" },
      { name: "thickness", note: "metres", default: "0.2 * width" },
      { name: "arrow", note: "head 1.8 * width wide, narrowing to a point", default: "false" },
      { name: "twist", note: "degrees of roll about the curve over its length", default: "0" },
      { name: "segments", note: "rings along the curve", range: [10, 400] },
      { name: "id, at, rotate, parent, material, color, explode, xray, anchors", note: "placement, material" },
    ],
    facts: "A closed solid with flat ends. Helix: points [r cos t, 0.15 t / 2pi, r sin t].",
    example: "kit3d.ribbon({id: 'strand', points: [[0, 0, 0], [0.1, 0.02, 0], [0.2, 0, 0], [0.3, 0.02, 0]], width: 0.04, arrow: true})",
  },
  build,
  gallery: [
    "kit3d.ribbon({id: 'helix', points: Array.from({length: 40}, (_, i) => [0.05 * Math.cos(i * 0.6), i * 0.008, 0.05 * Math.sin(i * 0.6)]), width: 0.03, thickness: 0.006, segments: 300})",
    "kit3d.ribbon({id: 'twisted', points: [[0, 0, 0], [0.3, 0, 0]], width: 0.05, twist: 180})",
  ],
};
