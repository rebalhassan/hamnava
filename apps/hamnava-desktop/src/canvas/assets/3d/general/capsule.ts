// A capsule: a round bar with hemispherical ends (a pill, a bacterium, a rounded rod). Built as a lathe
// profile so it is a closed solid with the lathe's start/end anchors at the two tips.
import type { Axis, Kit3D, Place } from "../../../kit3d/kit3d";
import type { Asset3d } from "../../asset3d";

const ARC = 16; // profile points per quarter circle

function build(kit: Kit3D, o: Place & { radius?: number; length?: number; axis?: Axis } = {}): string {
  const r = o.radius ?? 0.02;
  const length = o.length ?? r * 4;
  if (!(r > 0) || !Number.isFinite(r)) throw new Error("capsule radius must be a positive number of metres");
  if (!(length >= 2 * r) || !Number.isFinite(length)) throw new Error(`capsule length is tip to tip, so at least 2 * radius (${2 * r})`);
  const half = length / 2 - r; // half the straight middle
  const profile: [number, number][] = [];
  for (let i = 0; i <= ARC; i++) { const a = (i / ARC) * (Math.PI / 2); profile.push([r * Math.sin(a), -half - r * Math.cos(a)]); }
  for (let i = 0; i <= ARC; i++) { const a = (i / ARC) * (Math.PI / 2); profile.push([r * Math.cos(a), half + r * Math.sin(a)]); }
  return kit.lathe({ ...o, profile, axis: o.axis ?? "y" });
}

export const asset: Asset3d = {
  card: {
    id: "capsule", mode: "3d", kind: "part", domain: "general", call: "kit3d.capsule",
    summary: "A round bar with hemispherical ends: a pill, bacterium, rounded rod, pod or capsule body.",
    aliases: ["pill", "rounded cylinder", "bacterium", "bacillus", "pod", "lozenge"],
    answers: ["show a rod-shaped bacterium", "make a pill shape", "draw a rounded rod"],
    anchors: [{ name: "start", note: "tip at the low end of the axis" }, { name: "end", note: "tip at the high end" }],
    params: [
      { name: "radius", note: "metres", default: "0.02" },
      { name: "length", note: "tip to tip, metres, at least 2 * radius", default: "4 * radius" },
      { name: "axis", note: "x, y or z", default: "y" },
      { name: "id, at, rotate, parent, material, color, explode, xray, anchors", note: "placement: metres, degrees, a material preset name" },
    ],
    facts: "A closed solid at real size in metres. length equal to 2 * radius makes a sphere.",
    example: "kit3d.capsule({id: 'cell', radius: 0.5e-6, length: 3e-6, axis: 'x', material: {preset: 'paint', color: '#6aa84f'}})",
  },
  build,
  gallery: ["kit3d.capsule({id: 'ball', radius: 0.05, length: 0.1})", "kit3d.capsule({id: 'rod', radius: 0.005, length: 0.3, axis: 'z'})"],
};
