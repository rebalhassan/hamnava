// A 3D arrow from one point to another: a shaft with a cone head, for vectors and forces. One closed solid:
// a lathe profile built along +y, turned to the direction and moved to `from`. Anchors: tail, tip, mid.
import * as THREE from "three";
import { GEO } from "../../../kit3d/vendor/lab-kit.js";
import type { Kit3D, Place, Vec3 } from "../../../kit3d/kit3d";
import type { Asset3d } from "../../asset3d";

const finite3 = (v: unknown): v is Vec3 => Array.isArray(v) && v.length === 3 && v.every((n) => Number.isFinite(n));

function build(kit: Kit3D, o: Place & { from?: Vec3; to?: Vec3; radius?: number } = {}): string {
  const from = o.from ?? [0, 0, 0], to = o.to ?? [0, 1, 0];
  if (!finite3(from) || !finite3(to)) throw new Error("arrow3d needs from and to: [x, y, z] points in metres");
  const radius = o.radius ?? 0.01;
  if (!(radius > 0) || !Number.isFinite(radius)) throw new Error("arrow3d radius must be a positive number of metres");
  const dir = new THREE.Vector3(to[0] - from[0], to[1] - from[1], to[2] - from[2]);
  const length = dir.length();
  if (!(length > 0)) throw new Error("arrow3d from and to must be different points: an arrow needs a length");
  // Head: 4 radii long, 2 radii wide, but never more than half the arrow.
  const head = Math.min(4 * radius, length / 2), shaft = length - head;
  const profile: [number, number][] = [[0, 0], [radius, 0], [radius, shaft], [2 * radius, shaft], [0, length]];
  const geo = GEO.lathe(profile, 48);
  geo.applyQuaternion(new THREE.Quaternion().setFromUnitVectors(new THREE.Vector3(0, 1, 0), dir.normalize()));
  geo.translate(from[0], from[1], from[2]);
  const mid = [(from[0] + to[0]) / 2, (from[1] + to[1]) / 2, (from[2] + to[2]) / 2] as Vec3;
  return kit.mesh(geo, o, { anchors: { tail: from, tip: to, mid } });
}

export const asset: Asset3d = {
  card: {
    id: "arrow3d", mode: "3d", kind: "part", domain: "general", call: "kit3d.arrow3d",
    summary: "A 3D arrow from one point to another with a cone head: a vector, velocity, force or field direction.",
    aliases: ["vector", "force arrow", "3d arrow", "direction arrow", "velocity arrow", "pointer"],
    answers: ["show a force acting on a body", "draw a velocity vector", "point along a field direction"],
    anchors: [
      { name: "tail", note: "the start point, from" },
      { name: "tip", note: "the arrowhead, to" },
      { name: "mid", note: "halfway along the arrow" },
    ],
    params: [
      { name: "from", note: "[x, y, z] metres: the tail" },
      { name: "to", note: "[x, y, z] metres: the tip; must differ from from" },
      { name: "radius", note: "metres: the shaft's radius; the head is 2 radii wide", default: "0.01" },
      { name: "id, at, rotate, parent, material, color, explode, xray, anchors", note: "placement: metres, degrees, a material preset name" },
    ],
    facts: "A closed solid at real size in metres. The head is 4 radii long, or half the arrow if the arrow is shorter.",
    example: "kit3d.arrow3d({id: 'force', from: [0, 0, 0], to: [0.3, 0.2, 0], radius: 0.01, material: {preset: 'paint', color: '#e74c3c'}})",
  },
  build,
  gallery: [
    "kit3d.arrow3d({id: 'short', from: [0, 0, 0], to: [0, 0.02, 0], radius: 0.002})",
    "kit3d.arrow3d({id: 'diag', from: [0, 0, 0], to: [-0.2, 0.1, 0.15], radius: 0.006})",
  ],
};
