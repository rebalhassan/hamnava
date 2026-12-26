// A plotted function surface: height z = f(x, y) over a rectangle, drawn as an open grid (a math plot).
// x and the second argument run across the size; the height runs along +y. Open, so userData.open is set.
import * as THREE from "three";
import type { Kit3D, Place } from "../../../kit3d/kit3d";
import type { Asset3d } from "../../asset3d";

const finiteOr0 = (v: unknown): number => (typeof v === "number" && Number.isFinite(v) ? v : 0);

function build(kit: Kit3D, o: Place & { f?: (x: number, y: number) => number; size?: [number, number]; resolution?: number } = {}): string {
  const f = o.f;
  if (typeof f !== "function") throw new Error("surface needs f: (x, y) => z, a function of two numbers that returns the height");
  const [w, d] = o.size ?? [2, 2];
  if (!(w > 0) || !(d > 0) || !Number.isFinite(w) || !Number.isFinite(d)) throw new Error("surface size must be [width, depth] of positive metres");
  const res = Math.round(Math.min(Math.max(o.resolution ?? 48, 2), 200));
  const geo = new THREE.PlaneGeometry(w, d, res, res).rotateX(-Math.PI / 2); // now in the xz plane, y = 0
  const pos = geo.getAttribute("position");
  for (let k = 0; k < pos.count; k++) {
    const x = pos.getX(k), y = -pos.getZ(k); // after the turn, the plane's y is -z
    let h = 0;
    try { h = finiteOr0(f(x, y)); } catch { h = 0; }
    pos.setY(k, h);
  }
  pos.needsUpdate = true;
  geo.computeVertexNormals();
  const id = kit.mesh(geo, { ...o, material: o.material ?? "paint" });
  const mesh = kit.get(id) as THREE.Mesh;
  mesh.userData.open = true;
  (mesh.material as THREE.Material).side = THREE.DoubleSide;
  return id;
}

export const asset: Asset3d = {
  card: {
    id: "surface", mode: "3d", kind: "part", domain: "math", call: "kit3d.surface",
    summary: "A plotted surface z = f(x, y) over a rectangle, drawn as a grid: a 3D function graph.",
    aliases: ["function plot", "3d graph", "height map", "surface plot", "graph of f(x, y)", "mesh plot"],
    answers: ["plot a two-variable function", "show a sine wave surface", "draw a saddle surface"],
    anchors: [],
    params: [
      { name: "f", note: "(x, y) => z: a JavaScript function of two numbers; bad values become 0" },
      { name: "size", note: "[width, depth] of the rectangle in model units", default: "[2, 2]" },
      { name: "resolution", note: "grid cells along each side", range: [2, 200], default: "48" },
      { name: "id, at, rotate, parent, material, color, explode, xray", note: "placement and a material preset name" },
    ],
    facts: "An open sheet: it has no thickness and no solid check applies. It is drawn double-sided, so both faces show.",
    example: "kit3d.surface({id: 's', f: (x, y) => Math.sin(x * 3) * Math.cos(y * 3) * 0.2, size: [2, 2]})",
  },
  build,
  gallery: [
    "kit3d.surface({id: 'bowl', f: (x, y) => (x * x + y * y) * 0.5, size: [2, 2], resolution: 24})",
    "kit3d.surface({id: 'ridge', f: (x, y) => Math.exp(-(x * x + y * y) * 4), size: [3, 3], resolution: 96})",
  ],
};
