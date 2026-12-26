// A blob: a metaball surface for organs, cells, nuclei and droplets. Balls blend where they overlap.
// Surface nets over a padded grid: one indexed closed mesh (shared vertices, so smooth normals, no open edges).
import * as THREE from "three";
import type { Kit3D, Place, Vec3 } from "../../../kit3d/kit3d";
import type { Asset3d } from "../../asset3d";

interface Ball { at: Vec3; r: number; name?: string }

const finite3 = (v: unknown): v is Vec3 => Array.isArray(v) && v.length === 3 && v.every((n) => Number.isFinite(n));

/** Closed isosurface of sum((r / d) ^ power) = 1 over the balls; `resolution` cells on the longest side. */
export function blobGeometry(balls: Ball[], resolution: number, smooth: number): THREE.BufferGeometry {
  const power = 2 / smooth;
  const lo = [Infinity, Infinity, Infinity], hi = [-Infinity, -Infinity, -Infinity];
  let rMax = 0;
  for (const b of balls) {
    rMax = Math.max(rMax, b.r);
    for (let a = 0; a < 3; a++) { lo[a] = Math.min(lo[a], b.at[a]); hi[a] = Math.max(hi[a], b.at[a]); }
  }
  // Where the surface can reach: n coincident balls push it out to r * n^(1/power); pad past that.
  const pad = rMax * Math.pow(balls.length, 1 / power) * 1.1 + rMax * 0.1;
  for (let a = 0; a < 3; a++) { lo[a] -= pad; hi[a] += pad; }
  const size = Math.max(hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]);
  const h = size / resolution;
  const n = [0, 1, 2].map((a) => Math.ceil((hi[a] - lo[a]) / h)); // cells per axis
  const [nx, ny, nz] = n, sx = nx + 1, sy = ny + 1;
  const field = new Float32Array(sx * sy * (nz + 1));
  const at = (i: number, j: number, k: number) => i + sx * (j + sy * k);
  for (let k = 0; k <= nz; k++) for (let j = 0; j <= ny; j++) for (let i = 0; i <= nx; i++) {
    const x = lo[0] + i * h, y = lo[1] + j * h, z = lo[2] + k * h;
    let f = 0;
    for (const b of balls) {
      const d2 = Math.max((x - b.at[0]) ** 2 + (y - b.at[1]) ** 2 + (z - b.at[2]) ** 2, 1e-12 * b.r * b.r);
      f += Math.pow((b.r * b.r) / d2, power / 2);
    }
    field[at(i, j, k)] = f - 1; // positive inside
  }

  const cellVertex = new Int32Array(nx * ny * nz).fill(-1);
  const pos: number[] = [];
  const corner = [[0, 0, 0], [1, 0, 0], [0, 1, 0], [1, 1, 0], [0, 0, 1], [1, 0, 1], [0, 1, 1], [1, 1, 1]];
  const edges = [[0, 1], [2, 3], [4, 5], [6, 7], [0, 2], [1, 3], [4, 6], [5, 7], [0, 4], [1, 5], [2, 6], [3, 7]];
  for (let k = 0; k < nz; k++) for (let j = 0; j < ny; j++) for (let i = 0; i < nx; i++) {
    const v = corner.map(([a, b, c]) => field[at(i + a, j + b, k + c)]);
    let sum = 0, nIn = 0;
    for (const x of v) if (x > 0) nIn++;
    if (nIn === 0 || nIn === 8) continue;
    const p = [0, 0, 0];
    for (const [a, b] of edges) {
      if ((v[a] > 0) === (v[b] > 0)) continue;
      const t = v[a] / (v[a] - v[b]);
      for (let ax = 0; ax < 3; ax++) p[ax] += corner[a][ax] + (corner[b][ax] - corner[a][ax]) * t;
      sum++;
    }
    cellVertex[i + nx * (j + ny * k)] = pos.length / 3;
    pos.push(lo[0] + (i + p[0] / sum) * h, lo[1] + (j + p[1] / sum) * h, lo[2] + (k + p[2] / sum) * h);
  }

  // One quad per grid edge that crosses the surface, joining the four cells around it.
  const cv = (i: number, j: number, k: number) => cellVertex[i + nx * (j + ny * k)];
  const index: number[] = [];
  const quad = (a: number, b: number, c: number, d: number, flip: boolean) => {
    if (flip) index.push(a, c, b, a, d, c); else index.push(a, b, c, a, c, d);
  };
  for (let k = 1; k < nz; k++) for (let j = 1; j < ny; j++) for (let i = 1; i < nx; i++) {
    const in0 = field[at(i, j, k)] > 0;
    if (j < ny && k < nz && i < nx) {
      if (in0 !== field[at(i + 1, j, k)] > 0) quad(cv(i, j - 1, k - 1), cv(i, j, k - 1), cv(i, j, k), cv(i, j - 1, k), in0);
      if (in0 !== field[at(i, j + 1, k)] > 0) quad(cv(i - 1, j, k - 1), cv(i - 1, j, k), cv(i, j, k), cv(i, j, k - 1), in0);
      if (in0 !== field[at(i, j, k + 1)] > 0) quad(cv(i - 1, j - 1, k), cv(i, j - 1, k), cv(i, j, k), cv(i - 1, j, k), in0);
    }
  }
  const geo = new THREE.BufferGeometry();
  geo.setAttribute("position", new THREE.Float32BufferAttribute(pos, 3));
  geo.setIndex(index);
  // Make sure the faces point outward whatever the quad order above came out as.
  let volume = 0;
  const P = (i: number) => new THREE.Vector3(pos[3 * i], pos[3 * i + 1], pos[3 * i + 2]);
  for (let t = 0; t < index.length; t += 3) volume += P(index[t]).dot(new THREE.Vector3().crossVectors(P(index[t + 1]), P(index[t + 2])));
  if (volume < 0) for (let t = 0; t < index.length; t += 3) [index[t + 1], index[t + 2]] = [index[t + 2], index[t + 1]];
  geo.setIndex(index);
  geo.computeVertexNormals();
  return geo;
}

function build(kit: Kit3D, o: Place & { balls?: Ball[]; resolution?: number; smooth?: number } = {}): string {
  const balls = o.balls;
  if (!Array.isArray(balls) || balls.length === 0 || balls.length > 64) throw new Error("blob needs balls: 1 to 64 of {at: [x, y, z], r} in metres");
  const list = balls.map((b) => ({ at: b?.at, r: kit.value(b?.r, NaN), name: b?.name })) as Ball[];
  if (!list.every((b) => finite3(b.at) && b.r > 0 && Number.isFinite(b.r))) throw new Error("blob each ball needs at: [x, y, z] and r: a positive radius in metres");
  const smooth = o.smooth ?? 1;
  if (!(smooth >= 0.5 && smooth <= 2)) throw new Error("blob smooth must be between 0.5 (tight blends) and 2 (wide blends): send 1 for the default");
  const resolution = Math.round(Math.min(Math.max(o.resolution ?? 48, 16), 96));
  const anchors: Record<string, Vec3> = {};
  list.forEach((b, i) => { anchors[b.name ?? `ball${i}`] = b.at; });
  return kit.mesh(blobGeometry(list, resolution, smooth), o, { anchors });
}

export const asset: Asset3d = {
  card: {
    id: "blob", mode: "3d", kind: "part", domain: "general", call: "kit3d.blob",
    summary: "A smooth blobby solid from overlapping balls: organs, cells, nuclei, droplets, clouds.",
    aliases: ["metaball", "organ", "cell body", "droplet", "nucleus", "heart shape", "amoeba"],
    answers: ["draw a cell with a nucleus", "show two droplets merging", "make a lumpy organ like a stomach"],
    anchors: [{ name: "ball0", note: "centre of the first ball; ball1, ball2... follow, or each ball's own name" }],
    params: [
      { name: "balls", note: "[{at: [x, y, z], r, name?}, ...] metres; up to 64. Close balls merge into one body" },
      { name: "resolution", note: "grid cells on the longest side; more is smoother and slower", range: [16, 96], default: "48" },
      { name: "smooth", note: "how widely balls blend: 0.5 tight, 2 wide", range: [0.5, 2], default: "1" },
      { name: "id, at, rotate, parent, material, color, explode, xray, anchors", note: "placement: metres, degrees, a material preset name" },
    ],
    facts: "One closed solid with smooth normals. A lone ball is a sphere of radius r; neighbours bulge it a little.",
    example: "kit3d.blob({id: 'organ', balls: [{at: [0, 0, 0], r: 0.05}, {at: [0.06, 0.02, 0], r: 0.04}, {at: [-0.04, -0.04, 0.01], r: 0.035}], material: {preset: 'paint', color: '#c46a6a'}})",
  },
  build,
  gallery: [
    "kit3d.blob({id: 'drop', balls: [{at: [0, 0, 0], r: 0.03}], resolution: 24})",
    "kit3d.blob({id: 'chain', balls: Array.from({length: 8}, (_, i) => ({at: [i * 0.03, 0.01 * Math.sin(i), 0], r: 0.02})), smooth: 2, resolution: 64})",
  ],
};
