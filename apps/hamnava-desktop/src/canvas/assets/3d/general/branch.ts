// A branch: a recursive branching tree of tapered tubes: dendrites, bronchi, roots, plants, vessel trees.
// Each limb is a closed sweep tube; children start slightly inside the parent so they read as joined.
// All limbs merge into one geometry (at most 2^(depth+1) - 1 limbs, depth up to 6).
import * as THREE from "three";
import { mergeGeometries } from "three/addons/utils/BufferGeometryUtils.js";
import { rng } from "../../../kit3d/vendor/lab-kit.js";
import type { Kit3D, Place, Vec3 } from "../../../kit3d/kit3d";
import type { Asset3d } from "../../asset3d";
import { sweepGeometry } from "./sweep";

interface Opts { depth: number; length: number; radius: number; angle: number; ratio: number; seed: number }

/** The merged geometry of a tree growing up +Y from the origin. */
export function branchGeometry(o: Opts): THREE.BufferGeometry {
  const rand = rng(o.seed);
  const pieces: THREE.BufferGeometry[] = [];
  const grow = (from: THREE.Vector3, dir: THREE.Vector3, length: number, r0: number, level: number) => {
    const r1 = r0 * o.ratio;
    const end = from.clone().addScaledVector(dir, length);
    let mid = from.clone().lerp(end, 0.5);
    if (level > 0) { // a gentle bend; the main stem stays straight
      const side = new THREE.Vector3(rand() - 0.5, rand() - 0.5, rand() - 0.5).cross(dir).normalize();
      mid = mid.addScaledVector(side, length * 0.06 * rand());
    }
    const pts = [from, mid, end].map((p) => p.toArray() as Vec3);
    pieces.push(sweepGeometry(pts, [r0, (r0 + r1) / 2, r1], 6));
    if (level >= o.depth) return;
    const ref = Math.abs(dir.y) < 0.9 ? new THREE.Vector3(0, 1, 0) : new THREE.Vector3(1, 0, 0);
    const axis = new THREE.Vector3().crossVectors(dir, ref).normalize().applyAxisAngle(dir, rand() * Math.PI * 2);
    for (const sign of [1, -1]) {
      const a = o.angle * (0.75 + 0.5 * rand());
      const childDir = dir.clone().applyAxisAngle(axis, sign * a).normalize();
      // start a little inside the parent's end, so the rounded ends overlap
      grow(end.clone().addScaledVector(dir, -r1 * 0.5), childDir, length * o.ratio, r1, level + 1);
    }
  };
  grow(new THREE.Vector3(), new THREE.Vector3(0, 1, 0), o.length, o.radius, 0);
  return mergeGeometries(pieces, false) as THREE.BufferGeometry;
}

function build(kit: Kit3D, o: Place & { depth?: number; length?: number; radius?: number; angle?: number; ratio?: number; seed?: number } = {}): string {
  const depth = Math.round(o.depth ?? 4);
  if (!(depth >= 0 && depth <= 6)) throw new Error("branch depth must be 0 to 6 levels of forking: send 4 for a full tree");
  const length = kit.value(o.length, 0.1), radius = kit.value(o.radius, length * 0.05);
  const angle = kit.value(o.angle, 30), ratio = kit.value(o.ratio, 0.75);
  if (!(length > 0 && radius > 0)) throw new Error("branch length and radius must be positive metres: send e.g. length 0.1, radius 0.005");
  if (!(angle > 0 && angle < 90)) throw new Error("branch angle is degrees between a limb and its parent, above 0 and under 90: send 30");
  if (!(ratio >= 0.4 && ratio <= 0.95)) throw new Error("branch ratio scales radius and length per level, from 0.4 to 0.95: send 0.75");
  const geo = branchGeometry({ depth, length, radius, angle: (angle * Math.PI) / 180, ratio, seed: Math.round(o.seed ?? 1) });
  return kit.mesh(geo, o, { anchors: { base: [0, 0, 0], tip: [0, length, 0] } });
}

export const asset: Asset3d = {
  card: {
    id: "branch", mode: "3d", kind: "part", domain: "general", call: "kit3d.branch",
    summary: "A forking tree of tapered tubes: dendrites, bronchi, roots, plants, blood-vessel trees.",
    aliases: ["tree", "dendrite", "bronchial tree", "roots", "vessel tree", "fractal tree"],
    answers: ["show the bronchi in the lung", "draw a neuron dendrites", "make a branching tree"],
    anchors: [{ name: "base", note: "trunk start" }, { name: "tip", note: "end of the main stem" }],
    params: [
      { name: "depth", note: "levels of forking", range: [0, 6], default: "4" },
      { name: "length", note: "trunk length, metres", default: "0.1" },
      { name: "radius", note: "trunk radius, metres", default: "0.05 * length" },
      { name: "angle", note: "degrees between child and parent", range: [1, 89], default: "30" },
      { name: "ratio", note: "radius and length per level", range: [0.4, 0.95], default: "0.75" },
      { name: "seed", note: "same seed, same tree", default: "1" },
      { name: "id, at, rotate, parent, material, color, explode, xray, anchors", note: "placement: metres, degrees, a material preset name" },
    ],
    facts: "One merged solid, 2 forks per limb, growing up +y. Rotate it to grow sideways or down.",
    example: "kit3d.branch({id: 'tree', depth: 4, length: 0.1, angle: 32, seed: 3, color: '#8a5a3c'})",
  },
  build,
  gallery: [
    "kit3d.branch({id: 'twig', depth: 0, length: 0.05})",
    "kit3d.branch({id: 'bush', depth: 5, length: 0.08, angle: 45, ratio: 0.8, seed: 7})",
  ],
};
