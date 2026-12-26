// Keplerian orbit: moves a part round a focus on an ellipse, fast near the closest point and slow far away.
// Kepler's equation M = E - e sin E is solved by Newton iteration every frame, so any eccentricity below 1 works.
import * as THREE from "three";
import type { Kit3D, Live } from "../../../kit3d/kit3d";
import type { Asset3d } from "../../asset3d";
import { AXIS, isVec3, modelPoint, num, partState, toParentFrame } from "./motion-util";

/** Eccentric anomaly E for mean anomaly M (radians) and eccentricity e, by Newton iteration. */
export function solveKepler(M: number, e: number): number {
  const m = Math.atan2(Math.sin(M), Math.cos(M)); // wrap to (-pi, pi]
  let E = e > 0.8 ? Math.PI * Math.sign(m || 1) : m;
  for (let i = 0; i < 30; i++) {
    const d = (E - e * Math.sin(E) - m) / (1 - e * Math.cos(E));
    E -= d;
    if (Math.abs(d) < 1e-12) break;
  }
  return E + (M - m); // keep the winding so the result is continuous
}

interface Orbit { part: string; around?: string | [number, number, number]; a: Live; e?: Live; period: Live; phase?: Live; inclination?: Live; axis?: "x" | "y" | "z" }

function build(kit: Kit3D, o: Orbit): string {
  if (!o || typeof o !== "object") throw new Error("orbit needs {part, a, period}: send e.g. {part: 'moon', around: 'earth', a: 1, period: 10}");
  const p = partState(kit, o.part);
  if (o.around !== undefined && typeof o.around !== "string" && !isVec3(o.around)) throw new Error("orbit around must be a part id or [x, y, z]: send the id of the body it circles");
  if (typeof o.around === "string") kit.get(o.around.split(".")[0]); // a clear "no part" error now, not in the first frame
  num(kit, "orbit a", o.a, NaN, true); num(kit, "orbit period", o.period, NaN, true);
  if (!(num(kit, "orbit e", o.e, 0) >= 0 && num(kit, "orbit e", o.e, 0) < 1)) throw new Error("orbit e (eccentricity) must be from 0 up to but not including 1: send e.g. 0.2");
  const n = o.axis === undefined ? AXIS.y : AXIS[o.axis];
  if (!n) throw new Error('orbit axis must be "x", "y" or "z" (the normal of the orbit plane): send one of those');
  const ref = Math.abs(n.x) > 0.9 ? AXIS.y : AXIS.x;
  const P0 = ref.clone().sub(n.clone().multiplyScalar(ref.dot(n))).normalize(); // direction of the closest point
  const fixed = isVec3(o.around) ? new THREE.Vector3(...o.around) : null;
  let M = THREE.MathUtils.degToRad(num(kit, "orbit phase", o.phase, 0));
  const at = new THREE.Vector3(), Q = new THREE.Vector3(), P = new THREE.Vector3();
  return kit.drive(p.id, (_t, dt) => {
    const a = num(kit, "orbit a", o.a, 1, true), e = Math.min(0.999, Math.max(0, num(kit, "orbit e", o.e, 0)));
    const period = num(kit, "orbit period", o.period, 1, true), inc = THREE.MathUtils.degToRad(num(kit, "orbit inclination", o.inclination, 0));
    M += (2 * Math.PI * dt) / period;
    const E = solveKepler(M, e), b = a * Math.sqrt(1 - e * e);
    // the plane is tilted about P0 (the line of nodes); in it, x runs from the focus toward the closest point
    P.copy(P0);
    Q.crossVectors(n, P0).multiplyScalar(Math.cos(inc)).addScaledVector(n, Math.sin(inc));
    const focus = fixed ?? (o.around === undefined ? new THREE.Vector3() : modelPoint(kit, o.around));
    at.copy(focus).addScaledVector(P, a * (Math.cos(E) - e)).addScaledVector(Q, b * Math.sin(E));
    p.base.copy(toParentFrame(kit, p, at));
  }, "orbit");
}

export const asset: Asset3d = {
  card: {
    id: "orbit", mode: "3d", kind: "mechanism", domain: "space", call: "kit3d.orbit",
    summary: "Moves a part round a focus on a Kepler ellipse: moons, planets, satellites. Fast at periapsis.",
    aliases: ["orbital motion", "kepler orbit", "revolve", "planet orbit", "satellite orbit"],
    answers: ["how does the moon orbit the earth", "why are planets faster when close to the sun", "show a satellite orbit"],
    anchors: [],
    params: [
      { name: "part", note: "id of the body that moves" }, { name: "around", note: "id or [x, y, z] of the focus (the central body); default the origin" },
      { name: "a, e", note: "semi-major axis (metres) and eccentricity 0..0.99", range: [0, 0.99], default: "e 0" },
      { name: "period", note: "seconds per orbit, number or slider name" }, { name: "phase, inclination", note: "degrees: start position, plane tilt" }, { name: "axis", note: "orbit plane normal x, y or z", default: "y" },
    ],
    facts: "The part's resting position is replaced by the orbit. Closest point at +x of the focus. Stack orbits for a moon of a moon.",
    example: "kit3d.capsule({id: 'sun', radius: 0.1, length: 0.2, material: 'brass'}); kit3d.capsule({id: 'planet', radius: 0.03, length: 0.06, material: 'steel'}); kit3d.orbit({part: 'planet', around: 'sun', a: 0.6, e: 0.4, period: 8})",
  },
  build,
  gallery: ["kit3d.capsule({id: 'earth', radius: 0.08, length: 0.16}); kit3d.capsule({id: 'moon', radius: 0.02, length: 0.04}); kit3d.orbit({part: 'moon', around: 'earth', a: 0.4, period: 5, inclination: 25, phase: 90})"],
};
