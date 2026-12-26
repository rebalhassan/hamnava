// A reference grid on the floor (the xz plane) with x, y and z axes from the origin: lines, not meshes, so no
// solid check applies. Built as a THREE.Group of LineSegments and added as one part.
import * as THREE from "three";
import type { Kit3D, Place } from "../../../kit3d/kit3d";
import type { Asset3d } from "../../asset3d";

const MAX_LINES = 200;

/** Line segments from pairs of points, flattened: [x0, y0, z0, x1, y1, z1, ...]. */
function lines(color: number, pts: number[]): THREE.LineSegments {
  const geo = new THREE.BufferGeometry();
  geo.setAttribute("position", new THREE.Float32BufferAttribute(pts, 3));
  return new THREE.LineSegments(geo, new THREE.LineBasicMaterial({ color }));
}

function build(kit: Kit3D, o: Place & { size?: number; step?: number; axes?: boolean } = {}): string {
  const size = o.size ?? 1;
  if (!(size > 0) || !Number.isFinite(size)) throw new Error("grid3d size must be a positive number of metres: the grid's full width");
  const step = o.step ?? size / 10;
  if (!(step > 0) || !Number.isFinite(step)) throw new Error("grid3d step must be a positive number of metres");
  const n = Math.round(size / step);
  if (n < 1 || n > MAX_LINES) throw new Error(`grid3d step is too fine: size / step must be between 1 and ${MAX_LINES}, so use a larger step`);
  const half = size / 2;
  // n + 1 lines each way, spaced so the grid exactly fits size (the step is rounded to fit).
  const grid: number[] = [];
  for (let i = 0; i <= n; i++) {
    const t = -half + (size * i) / n;
    grid.push(-half, 0, t, half, 0, t); // lines along x at depth t
    grid.push(t, 0, -half, t, 0, half); // lines along z at width t
  }
  const group = new THREE.Group();
  group.add(lines(0x9aa3ad, grid));
  if (o.axes !== false) {
    group.add(lines(0xe74c3c, [0, 0, 0, half, 0, 0]));
    group.add(lines(0x2ecc71, [0, 0, 0, 0, half, 0]));
    group.add(lines(0x3498db, [0, 0, 0, 0, 0, half]));
  }
  return kit.add(group, o, {
    anchors: { origin: [0, 0, 0], xEnd: [half, 0, 0], yEnd: [0, half, 0], zEnd: [0, 0, half] },
  });
}

export const asset: Asset3d = {
  card: {
    id: "grid3d", mode: "3d", kind: "part", domain: "general", call: "kit3d.grid3d",
    summary: "A reference grid on the floor with x, y and z axes from the origin, for scale and orientation.",
    aliases: ["graph paper", "reference grid", "coordinate axes", "axes", "floor grid", "xyz axes"],
    answers: ["show the coordinate axes", "draw a grid for scale", "mark the origin in 3D"],
    anchors: [
      { name: "origin", note: "the point where the axes meet" },
      { name: "xEnd", note: "tip of the red x axis" },
      { name: "yEnd", note: "tip of the green y axis, straight up" },
      { name: "zEnd", note: "tip of the blue z axis" },
    ],
    params: [
      { name: "size", note: "full width of the grid, metres", default: "1" },
      { name: "step", note: "spacing between grid lines, metres (rounded to fit size)", default: "size / 10" },
      { name: "axes", note: "true draws the x, y and z axes; false draws only the grid", default: "true" },
      { name: "id, at, rotate, parent", note: "placement: metres and degrees" },
    ],
    facts: "Lines, not solids: the grid lies flat on y = 0 and the axes run from the origin to size / 2 in each positive direction.",
    example: "kit3d.grid3d({id: 'ref', size: 0.4, step: 0.04})",
  },
  build,
  gallery: [
    "kit3d.grid3d({id: 'big', size: 4, step: 0.5})",
    "kit3d.grid3d({id: 'plain', size: 1, step: 0.1, axes: false})",
  ],
};
