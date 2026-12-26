// Wave: ripples a part's own surface by moving its vertices as a travelling or standing wave.
// Base positions are kept in geometry.userData once, so the part can be re-sent or stopped without drift.
import * as THREE from "three";
import type { Kit3D, Live } from "../../../kit3d/kit3d";
import type { Asset3d } from "../../asset3d";
import { axisOf, num, partState } from "./motion-util";

interface Wave { part: string; amplitude: Live; wavelength: Live; speed: Live; along?: "x" | "y" | "z"; standing?: boolean; direction?: "x" | "y" | "z" }

function build(kit: Kit3D, o: Wave): string {
  if (!o || typeof o !== "object") throw new Error("wave needs {part, amplitude, wavelength, speed}: send e.g. {part: 'rope', amplitude: 0.02, wavelength: 0.3, speed: 0.5}");
  const p = partState(kit, o.part);
  const along = axisOf("wave along", o.along, "x"), dir = axisOf("wave direction", o.direction, "y");
  num(kit, "wave amplitude", o.amplitude, NaN); num(kit, "wave wavelength", o.wavelength, NaN, true); num(kit, "wave speed", o.speed, NaN);
  const meshes: { geo: THREE.BufferGeometry; base: Float32Array }[] = [];
  p.obj.traverse((m) => {
    if (!(m instanceof THREE.Mesh) || !(m.geometry instanceof THREE.BufferGeometry)) return;
    const pos = m.geometry.getAttribute("position") as THREE.BufferAttribute;
    const base = ((m.geometry.userData.waveBase as Float32Array | undefined) ??= new Float32Array(pos.array));
    meshes.push({ geo: m.geometry, base });
  });
  if (!meshes.length) throw new Error(`wave: part "${p.id}" has no mesh to deform: send a part made of a mesh (a box, capsule, pipe)`);
  let t = 0;
  return kit.drive(p.id, (_t, dt) => {
    t += dt;
    const amp = num(kit, "wave amplitude", o.amplitude, 0), k = (2 * Math.PI) / num(kit, "wave wavelength", o.wavelength, 1, true);
    const speed = num(kit, "wave speed", o.speed, 0), w = k * speed;
    for (const { geo, base } of meshes) {
      const pos = geo.getAttribute("position") as THREE.BufferAttribute;
      for (let i = 0; i < pos.count; i++) {
        const x = base[3 * i] * along.x + base[3 * i + 1] * along.y + base[3 * i + 2] * along.z;
        const u = amp * (o.standing ? Math.sin(k * x) * Math.cos(w * t) : Math.sin(k * x - w * t));
        pos.setXYZ(i, base[3 * i] + dir.x * u, base[3 * i + 1] + dir.y * u, base[3 * i + 2] + dir.z * u);
      }
      pos.needsUpdate = true;
      geo.computeVertexNormals();
      geo.computeBoundingSphere();
      geo.computeBoundingBox();
    }
  }, "wave");
}

export const asset: Asset3d = {
  card: {
    id: "wave-motion", mode: "3d", kind: "mechanism", domain: "physics", call: "kit3d.waveMotion",
    summary: "Ripples a part's own surface as a travelling or standing wave: rope, string, water, sound, flag.",
    aliases: ["ripple", "travelling wave", "standing wave", "oscillating string", "undulate"],
    answers: ["what does a wave look like", "show a standing wave on a string", "how does a transverse wave travel"],
    anchors: [],
    params: [
      { name: "part", note: "id of the part to deform; give it enough length and detail (a long box or pipe)" },
      { name: "amplitude, wavelength", note: "metres; each a number or slider name" }, { name: "speed", note: "metres per second along the part" },
      { name: "along", note: "axis the wave travels along: x, y or z", default: "x" }, { name: "direction", note: "axis the surface moves along: x, y or z", default: "y" },
      { name: "standing", note: "true: fixed nodes, no travel", default: "false" },
    ],
    facts: "Moves vertices, so the part needs vertices where the wave is: a plain box has only corners. Use a pipe, or a surface/box with many segments.",
    example: "kit3d.pipe({id: 'rope', points: [[-0.5, 0, 0], [-0.25, 0, 0], [0, 0, 0], [0.25, 0, 0], [0.5, 0, 0]], radius: 0.01}); kit3d.waveMotion({part: 'rope', amplitude: 0.04, wavelength: 0.5, speed: 0.4})",
  },
  build,
  gallery: ["kit3d.pipe({id: 'string', points: [[-0.5, 0, 0], [0, 0, 0], [0.5, 0, 0]], radius: 0.008}); kit3d.waveMotion({part: 'string', amplitude: 0.05, wavelength: 1, speed: 0.5, standing: true})"],
};
