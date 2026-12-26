// A torus: a ring like a tyre, a donut or a magnetic coil's hole. The hole runs along `axis` (default y).
// Built from TorusGeometry turned from its own z axis, so it is a closed solid with a rim anchor on its outer edge.
import * as THREE from "three";
import type { Axis, Kit3D, Place } from "../../../kit3d/kit3d";
import type { Asset3d } from "../../asset3d";

const AXES: Record<Axis, THREE.Vector3> = { x: new THREE.Vector3(1, 0, 0), y: new THREE.Vector3(0, 1, 0), z: new THREE.Vector3(0, 0, 1) };

function build(kit: Kit3D, o: Place & { radius?: number; tube?: number; axis?: Axis } = {}): string {
  const radius = o.radius ?? 0.05, tube = o.tube ?? radius * 0.25;
  if (!(radius > 0) || !Number.isFinite(radius)) throw new Error("torus radius must be a positive number of metres: the distance from the hole's centre to the tube's centre");
  if (!(tube > 0) || !Number.isFinite(tube)) throw new Error("torus tube must be a positive number of metres: the tube's own radius");
  if (tube >= radius) throw new Error(`torus tube (${tube}) must be smaller than radius (${radius}), or the ring folds into itself`);
  const axis = o.axis ?? "y";
  // TorusGeometry lies in the xy plane (hole along z); turn it so the hole runs along `axis`.
  const q = new THREE.Quaternion().setFromUnitVectors(AXES.z, AXES[axis]);
  const geo = new THREE.TorusGeometry(radius, tube, 24, 96).applyQuaternion(q);
  const rim = new THREE.Vector3(radius + tube, 0, 0).applyQuaternion(q);
  return kit.mesh(geo, o, { axis, anchors: { rim: [rim.x, rim.y, rim.z] } });
}

export const asset: Asset3d = {
  card: {
    id: "torus", mode: "3d", kind: "part", domain: "general", call: "kit3d.torus",
    summary: "A ring like a tyre or donut: a closed loop of round section with its hole along an axis.",
    aliases: ["ring", "donut", "doughnut", "tyre", "o-ring", "annulus", "hoop"],
    answers: ["show a ring-shaped part", "draw a donut", "make an O-ring seal"],
    anchors: [{ name: "rim", note: "outer edge of the ring, in the plane through the hole's centre" }],
    params: [
      { name: "radius", note: "metres, from the hole's centre to the tube's centre", default: "0.05" },
      { name: "tube", note: "metres, the tube's own radius; less than radius", default: "radius / 4" },
      { name: "axis", note: "x, y or z: the direction the hole runs", default: "y" },
      { name: "id, at, rotate, parent, material, color, explode, xray, anchors", note: "placement: metres, degrees, a material preset name" },
    ],
    facts: "A closed solid at real size in metres. The hole runs along axis; the overall outer diameter is 2 * (radius + tube).",
    example: "kit3d.torus({id: 'ring', radius: 0.05, tube: 0.008, axis: 'z', material: {preset: 'paint', color: '#c0392b'}})",
  },
  build,
  gallery: [
    "kit3d.torus({id: 'thin', radius: 0.1, tube: 0.002})",
    "kit3d.torus({id: 'fat', radius: 0.05, tube: 0.04, axis: 'x'})",
  ],
};
