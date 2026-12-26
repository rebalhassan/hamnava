// A moving water sheet: a flat grid whose heights are two sine waves that travel across it, computed per frame.
// The sheet is open (no solid check) and uses the 'fluid' material unless one is given. Earth domain.
import * as THREE from "three";
import type { Kit3D, Live, Place } from "../../../kit3d/kit3d";
import type { Asset3d } from "../../asset3d";

const RES = 96; // grid cells along each side

function build(kit: Kit3D, o: Place & { size?: [number, number]; amplitude?: Live; wavelength?: number; speed?: Live } = {}): string {
  const [w, d] = o.size ?? [2, 2];
  if (!(w > 0) || !(d > 0) || !Number.isFinite(w) || !Number.isFinite(d)) throw new Error("wavy-surface size must be [width, depth] of positive metres");
  const wavelength = o.wavelength ?? 0.5;
  if (!(wavelength > 0) || !Number.isFinite(wavelength)) throw new Error("wavy-surface wavelength must be a positive number of metres");
  const geo = new THREE.PlaneGeometry(w, d, RES, RES).rotateX(-Math.PI / 2); // in the xz plane, y = 0
  const pos = geo.getAttribute("position");
  // Keep the flat base positions: each frame moves only y from these.
  const baseX = Float32Array.from({ length: pos.count }, (_, k) => pos.getX(k));
  const baseZ = Float32Array.from({ length: pos.count }, (_, k) => pos.getZ(k));
  const id = kit.mesh(geo, { ...o, material: o.material ?? "fluid" });
  (kit.get(id) as THREE.Mesh).userData.open = true;
  return kit.drive(id, (time) => {
    const amp = kit.value(o.amplitude, 0.02), speed = kit.value(o.speed, 0.5);
    const tau = 2 * Math.PI;
    for (let k = 0; k < pos.count; k++) {
      const x = baseX[k], z = baseZ[k];
      // main wave along x, plus a smaller cross wave along z at another wavelength and speed
      const main = Math.sin(tau * (x / wavelength - speed * time));
      const cross = 0.4 * Math.sin(tau * (z / (wavelength * 1.3) - speed * 0.7 * time));
      pos.setY(k, amp * (main + cross));
    }
    pos.needsUpdate = true;
    geo.computeVertexNormals();
  }, "waves");
}

export const asset: Asset3d = {
  card: {
    id: "wavy-surface", mode: "3d", kind: "part", domain: "earth", call: "kit3d.wavySurface",
    summary: "A flat water sheet whose waves travel across it, animated every frame.",
    aliases: ["water", "waves", "sea surface", "lake", "ocean", "ripples", "fluid surface", "water surface"],
    answers: ["show waves moving on a lake", "animate a water surface", "draw ocean swell"],
    anchors: [],
    params: [
      { name: "size", note: "[width, depth] of the sheet, metres", default: "[2, 2]" },
      { name: "amplitude", note: "wave height in metres; a slider name works", default: "0.02" },
      { name: "wavelength", note: "metres between wave crests along x", default: "0.5" },
      { name: "speed", note: "wave cycles per second; a slider name works", default: "0.5" },
      { name: "id, at, rotate, parent, material, color, explode, xray", note: "placement and a material preset name" },
    ],
    facts: "An open sheet that moves: heights are the sum of a main wave and a smaller cross wave. Pass amplitude or speed as a slider name to change them live.",
    example: "kit3d.wavySurface({id: 'lake', size: [2, 2], amplitude: 0.03, wavelength: 0.5, speed: 0.4})",
  },
  build,
  gallery: [
    "kit3d.wavySurface({id: 'swell', size: [4, 4], amplitude: 0.08, wavelength: 1.5, speed: 0.2})",
    "kit3d.wavySurface({id: 'ripple', size: [1, 1], amplitude: 0.005, wavelength: 0.1, speed: 1.5})",
  ],
};
