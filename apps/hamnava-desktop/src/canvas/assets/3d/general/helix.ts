// A helix: a round tube coiled around the y axis, like a spring, coil or DNA-free helical wire.
// Points are sampled along the coil and swept with sweep.ts, so the ends are rounded and the tube is closed.
import type { Kit3D, Place } from "../../../kit3d/kit3d";
import type { Asset3d } from "../../asset3d";
import { sweepGeometry } from "./sweep";

const SAMPLES_PER_TURN = 32;

function build(kit: Kit3D, o: Place & { radius?: number; pitch?: number; turns?: number; wire?: number } = {}): string {
  const radius = o.radius ?? 0.02, pitch = o.pitch ?? 0.01, turns = o.turns ?? 3, wire = o.wire ?? 0.002;
  if (!(radius > 0) || !Number.isFinite(radius)) throw new Error("helix radius must be a positive number of metres: the coil's radius");
  if (!(wire > 0) || !Number.isFinite(wire)) throw new Error("helix wire must be a positive number of metres: the wire's radius");
  if (wire >= radius) throw new Error(`helix wire (${wire}) must be smaller than radius (${radius}), or the coil folds into itself`);
  if (!(pitch > 2 * wire) || !Number.isFinite(pitch)) throw new Error(`helix pitch must be more than 2 * wire (${2 * wire}), or the turns touch`);
  if (!(turns > 0) || turns > 200) throw new Error("helix turns must be more than 0 and at most 200");
  const n = Math.max(8, Math.round(turns * SAMPLES_PER_TURN));
  const points: [number, number, number][] = [];
  for (let i = 0; i <= n; i++) {
    const th = (i / n) * turns * Math.PI * 2;
    points.push([radius * Math.cos(th), (pitch * th) / (Math.PI * 2), radius * Math.sin(th)]);
  }
  const geo = sweepGeometry(points, points.map(() => wire), Math.min(n, 400));
  const end = points[points.length - 1];
  return kit.mesh(geo, o, { anchors: { start: points[0], end } });
}

export const asset: Asset3d = {
  card: {
    id: "helix", mode: "3d", kind: "part", domain: "general", call: "kit3d.helix",
    summary: "A round wire coiled around an axis, like a spring, coil or helical tube; rounded at both ends.",
    aliases: ["coil", "spiral", "spring", "helical wire", "corkscrew", "solenoid winding"],
    answers: ["show a coiled spring", "draw a helical wire", "make a corkscrew shape"],
    anchors: [
      { name: "start", note: "the first end of the coil, at y = 0" },
      { name: "end", note: "the last end of the coil" },
    ],
    params: [
      { name: "radius", note: "metres: the coil's radius to the wire's centre", default: "0.02" },
      { name: "pitch", note: "metres of rise per turn; more than 2 * wire", default: "0.01" },
      { name: "turns", note: "number of turns", range: [0.5, 200], default: "3" },
      { name: "wire", note: "metres: the wire's own radius; less than radius", default: "0.002" },
      { name: "id, at, rotate, parent, material, color, explode, xray, anchors", note: "placement: metres, degrees, a material preset name" },
    ],
    facts: "A closed solid along the y axis, starting at y = 0. Total height is pitch * turns plus the wire's diameter.",
    example: "kit3d.helix({id: 'coil', radius: 0.02, pitch: 0.012, turns: 4, wire: 0.002, material: {preset: 'paint', color: '#b87333'}})",
  },
  build,
  gallery: [
    "kit3d.helix({id: 'tight', radius: 0.01, pitch: 0.005, turns: 8, wire: 0.001})",
    "kit3d.helix({id: 'loose', radius: 0.03, pitch: 0.2, turns: 1.5, wire: 0.006})",
  ],
};
