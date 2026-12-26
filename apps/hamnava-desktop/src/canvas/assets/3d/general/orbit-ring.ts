// An orbit: a thin closed tube along an ellipse with one focus at the origin (where the star or planet sits).
// Traced in polar form r = a(1 - e^2) / (1 + e cos t) and turned so its plane's normal runs along `axis`.
import * as THREE from "three";
import type { Axis, Kit3D, Place, Vec3 } from "../../../kit3d/kit3d";
import type { Asset3d } from "../../asset3d";

const AXES: Record<Axis, THREE.Vector3> = { x: new THREE.Vector3(1, 0, 0), y: new THREE.Vector3(0, 1, 0), z: new THREE.Vector3(0, 0, 1) };

/** The ellipse in the xz plane (normal along y), focus at the origin, periapsis on +x. */
class Orbit extends THREE.Curve<THREE.Vector3> {
  constructor(private readonly a: number, private readonly e: number) { super(); }
  getPoint(t: number, target = new THREE.Vector3()): THREE.Vector3 {
    const th = t * Math.PI * 2;
    const r = (this.a * (1 - this.e * this.e)) / (1 + this.e * Math.cos(th));
    return target.set(r * Math.cos(th), 0, r * Math.sin(th));
  }
}

function build(kit: Kit3D, o: Place & { a?: number; e?: number; tube?: number; axis?: Axis } = {}): string {
  const a = o.a ?? 1, e = o.e ?? 0;
  if (!(a > 0) || !Number.isFinite(a)) throw new Error("orbit-ring a is the semi-major axis: a positive number of metres");
  if (!(e >= 0 && e <= 0.95)) throw new Error("orbit-ring e is the eccentricity: 0 (a circle) up to 0.95");
  const periapsis = a * (1 - e), apoapsis = a * (1 + e);
  const tube = o.tube ?? a * 0.002;
  if (!(tube > 0) || tube >= periapsis) throw new Error(`orbit-ring tube must be positive and less than the periapsis distance (${periapsis}): try a smaller tube`);
  const axis = o.axis ?? "y";
  const q = new THREE.Quaternion().setFromUnitVectors(AXES.y, AXES[axis]);
  const geo = new THREE.TubeGeometry(new Orbit(a, e), 256, tube, 12, true).applyQuaternion(q);
  const at = (x: number): Vec3 => {
    const v = new THREE.Vector3(x, 0, 0).applyQuaternion(q);
    return [v.x, v.y, v.z];
  };
  return kit.mesh(geo, o, {
    axis,
    anchors: { focus: [0, 0, 0], periapsis: at(periapsis), apoapsis: at(-apoapsis) },
  });
}

export const asset: Asset3d = {
  card: {
    id: "orbit-ring", mode: "3d", kind: "part", domain: "space", call: "kit3d.orbitRing",
    summary: "A thin closed ring along an elliptical orbit, with the central body at one focus.",
    aliases: ["orbit", "elliptical orbit", "orbital path", "kepler orbit", "planet path"],
    answers: ["show a planet's orbit around the sun", "draw an elliptical orbit", "show periapsis and apoapsis"],
    anchors: [
      { name: "focus", note: "the origin, where the central body sits" },
      { name: "periapsis", note: "closest point to the focus" },
      { name: "apoapsis", note: "farthest point from the focus" },
    ],
    params: [
      { name: "a", note: "semi-major axis, metres", default: "1" },
      { name: "e", note: "eccentricity: 0 is a circle, 0.95 is very elongated", range: [0, 0.95], default: "0" },
      { name: "tube", note: "metres: ring radius, under the periapsis distance", default: "a / 500" },
      { name: "axis", note: "x, y or z: the normal of the orbit's plane", default: "y" },
      { name: "id, at, rotate, parent, material, color, explode, xray, anchors", note: "placement: metres, degrees, a material preset name" },
    ],
    facts: "A closed solid tube. Periapsis is a(1 - e) from the focus, apoapsis a(1 + e).",
    example: "kit3d.orbitRing({id: 'orbit', a: 1, e: 0.4, tube: 0.004, material: {preset: 'paint', color: '#f1c40f'}})",
  },
  build,
  gallery: [
    "kit3d.orbitRing({id: 'circle', a: 1, e: 0, tube: 0.004})",
    "kit3d.orbitRing({id: 'comet', a: 1, e: 0.95, tube: 0.002, axis: 'x'})",
  ],
};
