// Follow: moves a part along a smooth CatmullRom path at constant speed (arc length, so corners do not
// speed it up). The path is a list of points or a pipe part (its start, mid and end anchors).
import * as THREE from "three";
import type { Kit3D, Live } from "../../../kit3d/kit3d";
import type { Asset3d } from "../../asset3d";
import { isVec3, modelPoint, num, partState, toParentFrame } from "./motion-util";

interface Follow { part: string; points: [number, number, number][] | string; speed: Live; loop?: boolean; align?: boolean }

/** The curve through `points` (a closed ring when loop is set and the last point repeats the first). */
export function pathCurve(points: THREE.Vector3[], loop: boolean): { curve: THREE.CatmullRomCurve3; ring: boolean } {
  const pts = points.filter((v, i) => i === 0 || v.distanceToSquared(points[i - 1]) > 1e-18);
  const ring = loop && pts.length > 3 && pts[0].distanceToSquared(pts[pts.length - 1]) < 1e-12;
  if (ring) pts.pop();
  if (pts.length < 2) throw new Error("follow needs a path of at least two different points: send points: [[x, y, z], [x, y, z], ...]");
  const curve = new THREE.CatmullRomCurve3(pts, ring, "centripetal");
  curve.arcLengthDivisions = 600;
  return { curve, ring };
}

function build(kit: Kit3D, o: Follow): string {
  if (!o || typeof o !== "object") throw new Error("follow needs {part, points, speed}: send e.g. {part: 'cell', points: [[0, 0, 0], [1, 0, 0]], speed: 0.2}");
  const p = partState(kit, o.part);
  let pts: THREE.Vector3[];
  if (typeof o.points === "string") {
    const path = o.points;
    pts = ["start", "mid", "end"].map((a) => modelPoint(kit, `${path}.${a}`)); // throws "no anchor" with the choices
  } else if (Array.isArray(o.points) && o.points.length >= 2 && o.points.every(isVec3)) pts = o.points.map((v) => new THREE.Vector3(...v));
  else throw new Error("follow points must be [[x, y, z], ...] with at least two points, or the id of a pipe part: send one of those");
  num(kit, "follow speed", o.speed, NaN);
  const { curve, ring } = pathCurve(pts, Boolean(o.loop));
  const length = curve.getLength();
  let s = 0;
  const x = new THREE.Vector3(1, 0, 0), tan = new THREE.Vector3();
  return kit.drive(p.id, (_t, dt) => {
    s += num(kit, "follow speed", o.speed, 0) * dt;
    const d = o.loop ? ((s % length) + length) % length : Math.min(length, Math.max(0, s));
    const u = length > 0 ? d / length : 0;
    p.base.copy(toParentFrame(kit, p, curve.getPointAt(u)));
    if (o.align) {
      curve.getTangentAt(ring ? u % 1 : Math.min(1, u), tan);
      if (p.parent) tan.transformDirection(new THREE.Matrix4().copy(kit.get(p.parent).matrixWorld).invert());
      p.rest.setFromUnitVectors(x, tan.normalize());
    }
  }, "follow");
}

export const asset: Asset3d = {
  card: {
    id: "follow", mode: "3d", kind: "mechanism", domain: "general", call: "kit3d.follow",
    summary: "Moves a part along a smooth path at a steady speed: blood cells in a vessel, a train on a track, signals.",
    aliases: ["travel along path", "move along curve", "track", "conveyor", "flow along"],
    answers: ["show blood cells flowing through a vessel", "make a train go round a track", "send a signal down an axon"],
    anchors: [],
    params: [
      { name: "part", note: "id of the part that moves" }, { name: "points", note: "[[x, y, z], ...] metres, at least 2; or the id of a pipe part (follows its start, mid, end)" },
      { name: "speed", note: "metres per second, number or slider name" }, { name: "loop", note: "true: start again at the end; repeat the first point last for a smooth ring" },
      { name: "align", note: "true: turns the part so its +x faces the way it travels", default: "false" },
    ],
    facts: "Constant speed by arc length. Send one call per moving part, with different speeds or start points via a longer path. Without loop it stops at the end.",
    example: "kit3d.pipe({id: 'vessel', points: [[-0.5, 0, 0], [0, 0.1, 0], [0.5, 0, 0]], radius: 0.03}); kit3d.capsule({id: 'cell', radius: 0.01, length: 0.03, axis: 'x'}); kit3d.follow({part: 'cell', points: 'vessel', speed: 0.2, loop: true, align: true})",
  },
  build,
  gallery: ["kit3d.pipe({id: 'track', points: [[0, -0.03, 0], [0.5, -0.03, 0], [0.5, -0.03, 0.5], [0, -0.03, 0.5], [0, -0.03, 0]], radius: 0.005}); kit3d.box({id: 'train', size: [0.1, 0.05, 0.05]}); kit3d.follow({part: 'train', points: [[0, 0, 0], [0.5, 0, 0], [0.5, 0, 0.5], [0, 0, 0.5], [0, 0, 0]], speed: 0.3, loop: true, align: true})"],
};
