// Terrain as one closed solid: a top surface from a grid of heights, four side walls and a flat bottom.
// Give the heights as rows (z) of columns (x), or a function f(x, z) sampled on a grid. Earth domain.
import * as THREE from "three";
import type { Kit3D, Place } from "../../../kit3d/kit3d";
import type { Asset3d } from "../../asset3d";

const finiteOr0 = (v: unknown): number => (typeof v === "number" && Number.isFinite(v) ? v : 0);
type V3 = [number, number, number];

function build(kit: Kit3D, o: Place & { width?: number; depth?: number; heights?: number[][]; f?: (x: number, z: number) => number; base?: number; resolution?: number } = {}): string {
  const W = o.width ?? 1, D = o.depth ?? 1;
  if (!(W > 0) || !(D > 0) || !Number.isFinite(W) || !Number.isFinite(D)) throw new Error("heightfield needs width and depth: positive metres");
  let H: number[][];
  if (o.heights !== undefined) {
    const rows = o.heights;
    if (!Array.isArray(rows) || rows.length < 2 || !Array.isArray(rows[0]) || rows[0].length < 2) {
      throw new Error("heightfield heights needs at least 2 rows of at least 2 numbers each: heights[z][x] in metres");
    }
    const cols = rows[0].length;
    if (!rows.every((r) => Array.isArray(r) && r.length === cols && r.every((h) => Number.isFinite(h)))) {
      throw new Error("heightfield heights rows must all have the same length and contain only finite numbers");
    }
    H = rows;
  } else if (typeof o.f === "function") {
    const f = o.f;
    const n = Math.round(Math.min(Math.max(o.resolution ?? 32, 2), 200));
    H = Array.from({ length: n }, (_, j) => Array.from({ length: n }, (_, i) =>
      { try { return finiteOr0(f(-W / 2 + (W * i) / (n - 1), -D / 2 + (D * j) / (n - 1))); } catch { return 0; } }));
  } else {
    throw new Error("heightfield needs heights: [[...], ...] (rows of z, columns of x) or f: (x, z) => y");
  }
  const nz = H.length, nx = H[0].length;
  const x = (i: number): number => -W / 2 + (W * i) / (nx - 1);
  const z = (j: number): number => -D / 2 + (D * j) / (nz - 1);
  let minH = Infinity, maxH = -Infinity, lo: [number, number] = [0, 0], hi: [number, number] = [0, 0];
  for (let j = 0; j < nz; j++) for (let i = 0; i < nx; i++) {
    if (H[j][i] < minH) { minH = H[j][i]; lo = [i, j]; }
    if (H[j][i] > maxH) { maxH = H[j][i]; hi = [i, j]; }
  }
  const range = maxH - minH;
  const bottom = o.base ?? minH - (range > 0 ? range * 0.1 : Math.min(W, D) * 0.1);
  if (!(bottom < minH)) throw new Error(`heightfield base (${bottom}) must be below the lowest height (${minH})`);

  const pos: number[] = [];
  const index: number[] = [];
  const vertex = (p: V3): number => { pos.push(...p); return pos.length / 3 - 1; };
  // Each triangle is turned to face the outward hint, so every face points out of the solid.
  const tri = (a: number, b: number, c: number, out: V3): void => {
    const P = (k: number): V3 => [pos[3 * k], pos[3 * k + 1], pos[3 * k + 2]];
    const [pa, pb, pc] = [P(a), P(b), P(c)];
    const u = [pb[0] - pa[0], pb[1] - pa[1], pb[2] - pa[2]], v = [pc[0] - pa[0], pc[1] - pa[1], pc[2] - pa[2]];
    const n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
    const flip = n[0] * out[0] + n[1] * out[1] + n[2] * out[2] < 0;
    index.push(a, flip ? c : b, flip ? b : c);
  };

  // Top: a shared grid, so its normals are smooth.
  const top: number[][] = H.map((row, j) => row.map((h, i) => vertex([x(i), h, z(j)])));
  for (let j = 0; j < nz - 1; j++) for (let i = 0; i < nx - 1; i++) {
    const a = top[j][i], b = top[j][i + 1], c = top[j + 1][i + 1], d = top[j + 1][i];
    tri(a, b, c, [0, 1, 0]); tri(a, c, d, [0, 1, 0]);
  }
  // Bottom: a flat shared grid at `bottom`.
  const flat: number[][] = Array.from({ length: nz }, (_, j) => Array.from({ length: nx }, (_, i) => vertex([x(i), bottom, z(j)])));
  for (let j = 0; j < nz - 1; j++) for (let i = 0; i < nx - 1; i++) {
    const a = flat[j][i], b = flat[j][i + 1], c = flat[j + 1][i + 1], d = flat[j + 1][i];
    tri(a, c, b, [0, -1, 0]); tri(a, d, c, [0, -1, 0]);
  }
  // Walls: separate vertices, so each wall has its own flat normal and the edge stays crisp.
  const wall = (xa: number, za: number, ha: number, xb: number, zb: number, hb: number, out: V3): void => {
    const t1 = vertex([xa, ha, za]), t2 = vertex([xb, hb, zb]), b1 = vertex([xa, bottom, za]), b2 = vertex([xb, bottom, zb]);
    tri(t1, b1, b2, out); tri(t1, b2, t2, out);
  };
  for (let i = 0; i < nx - 1; i++) {
    wall(x(i), z(0), H[0][i], x(i + 1), z(0), H[0][i + 1], [0, 0, -1]);
    wall(x(i + 1), z(nz - 1), H[nz - 1][i + 1], x(i), z(nz - 1), H[nz - 1][i], [0, 0, 1]);
  }
  for (let j = 0; j < nz - 1; j++) {
    wall(x(0), z(j + 1), H[j + 1][0], x(0), z(j), H[j][0], [-1, 0, 0]);
    wall(x(nx - 1), z(j), H[j][nx - 1], x(nx - 1), z(j + 1), H[j + 1][nx - 1], [1, 0, 0]);
  }

  const geo = new THREE.BufferGeometry();
  geo.setAttribute("position", new THREE.Float32BufferAttribute(pos, 3));
  geo.setIndex(index);
  geo.computeVertexNormals();
  const at = (i: number, j: number): [number, number, number] => [x(i), H[j][i], z(j)];
  return kit.mesh(geo, o, { anchors: { highest: at(hi[0], hi[1]), lowest: at(lo[0], lo[1]) } });
}

export const asset: Asset3d = {
  card: {
    id: "heightfield", mode: "3d", kind: "part", domain: "earth", call: "kit3d.heightfield",
    summary: "Terrain as a closed block: a surface from a grid of heights with side walls and a flat base.",
    aliases: ["terrain", "landscape", "height map", "relief", "ground model"],
    answers: ["show a hilly landscape", "draw terrain with a highest point", "make a relief model"],
    anchors: [
      { name: "highest", note: "the top point of the terrain" },
      { name: "lowest", note: "the lowest point of the top surface" },
    ],
    params: [
      { name: "width", note: "metres along x", default: "1" },
      { name: "depth", note: "metres along z", default: "1" },
      { name: "heights", note: "[[...], ...]: rows along z, columns along x, metres" },
      { name: "f", note: "(x, z) => y, sampled on a grid instead of heights; bad values become 0" },
      { name: "resolution", note: "grid points per side when using f", range: [2, 200], default: "32" },
      { name: "base", note: "metres: height of the flat bottom", default: "10% below the lowest" },
      { name: "id, at, rotate, parent, material, color", note: "placement and material" },
    ],
    facts: "A closed solid: top, four walls, flat bottom. Heights are absolute y in metres; centred on x and z.",
    example: "kit3d.heightfield({id: 'hills', width: 2, depth: 2, f: (x, z) => 0.3 * Math.exp(-(x * x + z * z) * 3), base: -0.1})",
  },
  build,
  gallery: [
    "kit3d.heightfield({id: 'steps', width: 1, depth: 1, heights: [[0, 0.1, 0.2], [0.1, 0.2, 0.3], [0.2, 0.3, 0.4]]})",
    "kit3d.heightfield({id: 'flat', width: 1, depth: 1, heights: [[0, 0], [0, 0]]})",
  ],
};
