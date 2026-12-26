// Oscillator: a damped, optionally driven spring-mass on the part's position, stepped with RK4 at a fixed
// substep (1/240 s) so a slow frame cannot blow it up. m x'' = -k x - c x' + F cos(2 pi f t).
import type { Kit3D, Live } from "../../../kit3d/kit3d";
import type { Asset3d } from "../../asset3d";
import { rk4 } from "../../../kit3d/vendor/lab-kit.js";
import { axisOf, num, partState } from "./motion-util";

const SUBSTEP = 1 / 240;

interface Oscillator { part: string; along?: "x" | "y" | "z"; mass?: Live; k?: Live; damping?: Live; amplitude?: Live; driveFreq?: Live; driveForce?: Live }

function build(kit: Kit3D, o: Oscillator): string {
  if (!o || typeof o !== "object") throw new Error("oscillator needs {part}: send e.g. {part: 'mass', k: 40, mass: 1, amplitude: 0.1}");
  const p = partState(kit, o.part);
  const axis = axisOf("oscillator along", o.along, "x");
  for (const [n, v, d] of [["mass", o.mass, 1], ["k", o.k, 40]] as const) num(kit, `oscillator ${n}`, v, d, true);
  for (const [n, v] of [["damping", o.damping], ["amplitude", o.amplitude], ["driveFreq", o.driveFreq], ["driveForce", o.driveForce]] as const) num(kit, `oscillator ${n}`, v, 0);
  // the rest place stays on the part, so sending the oscillator again does not stack offsets
  const rest = ((p.obj.userData.oscRest as import("three").Vector3 | undefined) ??= p.base.clone());
  let y = [num(kit, "oscillator amplitude", o.amplitude, 0.1), 0]; // [displacement, velocity]
  let t = 0, spare = 0;
  return kit.drive(p.id, (_t, dt) => {
    const m = num(kit, "oscillator mass", o.mass, 1, true), k = num(kit, "oscillator k", o.k, 40, true), c = num(kit, "oscillator damping", o.damping, 0.5);
    const F = num(kit, "oscillator driveForce", o.driveForce, 0), w = 2 * Math.PI * num(kit, "oscillator driveFreq", o.driveFreq, 0);
    spare += dt;
    for (; spare >= SUBSTEP - 1e-12; spare -= SUBSTEP) {
      y = rk4((tt, s) => [s[1], (-k * s[0] - c * s[1] + F * Math.cos(w * tt)) / m], t, y, SUBSTEP);
      t += SUBSTEP;
    }
    p.base.copy(rest).addScaledVector(axis, y[0]);
  }, "oscillator");
}

export const asset: Asset3d = {
  card: {
    id: "oscillator", mode: "3d", kind: "mechanism", domain: "physics", call: "kit3d.oscillator",
    summary: "A damped, optionally driven spring-mass: the part bobs about its place (RK4). Pendulum-like, resonance.",
    aliases: ["spring mass", "harmonic oscillator", "vibration", "resonance", "damped oscillation", "bob"],
    answers: ["what is simple harmonic motion", "show resonance", "how does damping stop a spring bouncing"],
    anchors: [],
    params: [
      { name: "part", note: "id of the mass that moves" }, { name: "along", note: "axis it moves along: x, y or z", default: "x" },
      { name: "mass, k", note: "kg and spring constant N/m (period = 2 pi sqrt(mass / k))", default: "1, 40" }, { name: "damping", note: "N s/m; 0 never stops, large stops without bobbing", default: "0.5" },
      { name: "amplitude", note: "start displacement, metres", default: "0.1" }, { name: "driveFreq, driveForce", note: "Hz and N of a push on it; near sqrt(k/mass)/(2 pi) is resonance", default: "0" },
    ],
    facts: "Each number may be a slider name. Draw the spring yourself (kit3d.spring) if you want one; this moves only the mass.",
    example: "kit3d.box({id: 'block', size: [0.08, 0.08, 0.08], material: 'brass'}); kit3d.oscillator({part: 'block', along: 'y', mass: 1, k: 40, damping: 0.3, amplitude: 0.1})",
  },
  build,
  gallery: ["kit3d.box({id: 'mass', size: [0.06, 0.06, 0.06]}); kit3d.oscillator({part: 'mass', k: 25, damping: 0.1, amplitude: 0.02, driveFreq: 0.8, driveForce: 1})"],
};
