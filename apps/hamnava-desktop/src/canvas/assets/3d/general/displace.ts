// A displace: roughens an existing part with smooth seeded 3D noise, moving each vertex along its normal.
// Rocks, lumpy organs and rough planets from any base shape. Vertices are merged first so seams move together
// and the part stays a closed solid.
import * as THREE from "three";
import { mergeVertices } from "three/addons/utils/BufferGeometryUtils.js";
import { rng } from "../../../kit3d/vendor/lab-kit.js";
import type { Kit3D } from "../../../kit3d/kit3d";
import type { Asset3d } from "../../asset3d";

/** Smooth 3D value noise in -1..1 from a seeded lattice, two octaves. */
function noiseFn(seed: number): (x: number, y: number, z: number) => number {
  const rand = rng(seed * 7919 + 13);
  const N = 64, lattice = Float32Array.from({ length: N * N * N }, () => rand() * 2 - 1);
  const at = (i: number, j: number, k: number) => lattice[(((i % N) + N) % N) + N * ((((j % N) + N) % N) + N * (((k % N) + N) % N))];
  const fade = (t: number) => t * t * t * (t * (t * 6 - 15) + 10);
  const lerp = (a: number, b: number, t: number) => a + (b - a) * t;
  const one = (x: number, y: number, z: number) => {
    const i = Math.floor(x), j = Math.floor(y), k = Math.floor(z);
    const u = fade(x - i), v = fade(y - j), w = fade(z - k);
    return lerp(
      lerp(lerp(at(i, j, k), at(i + 1, j, k), u), lerp(at(i, j + 1, k), at(i + 1, j + 1, k), u), v),
      lerp(lerp(at(i, j, k + 1), at(i + 1, j, k + 1), u), lerp(at(i, j + 1, k + 1), at(i + 1, j + 1, k + 1), u), v), w);
  };
  return (x, y, z) => (one(x, y, z) * 0.7 + one(x * 2.3 + 17.1, y * 2.3 + 3.7, z * 2.3 + 9.2) * 0.3);
}

function build(kit: Kit3D, o: { part?: string; amount?: number; scale?: number; seed?: number } = {}): string {
  if (typeof o.part !== "string") throw new Error("displace needs part: the id of a part built earlier, like kit3d.displace({part: 'rock', amount: 0.01})");
  const amount = kit.value(o.amount, NaN);
  if (!Number.isFinite(amount)) throw new Error("displace needs amount: how far vertices move, in metres, e.g. 10% of the part's radius");
  const seed = Math.round(o.seed ?? 1);
  const noise = noiseFn(seed);
  const meshes: THREE.Mesh[] = [];
  kit.get(o.part).traverse((m) => { if (m instanceof THREE.Mesh) meshes.push(m); });
  if (meshes.length === 0) throw new Error(`displace: part "${o.part}" has no mesh to roughen: send the id of a shape such as a capsule or lathe`);
  for (const m of meshes) {
    const box = new THREE.Box3().setFromBufferAttribute(m.geometry.getAttribute("position") as THREE.BufferAttribute);
    const extent = Math.max(...box.getSize(new THREE.Vector3()).toArray());
    const wavelength = o.scale ?? extent / 2; // metres across one lump
    if (!(wavelength > 0) || !Number.isFinite(wavelength)) throw new Error("displace scale must be a positive size in metres: one lump is about this wide");
    const bare = new THREE.BufferGeometry().setAttribute("position", m.geometry.getAttribute("position")).setIndex(m.geometry.getIndex());
    const geo = mergeVertices(bare, extent * 1e-5);
    geo.computeVertexNormals();
    const p = geo.getAttribute("position") as THREE.BufferAttribute, n = geo.getAttribute("normal") as THREE.BufferAttribute;
    const f = 1 / wavelength;
    for (let i = 0; i < p.count; i++) {
      const d = amount * noise(p.getX(i) * f, p.getY(i) * f, p.getZ(i) * f);
      p.setXYZ(i, p.getX(i) + n.getX(i) * d, p.getY(i) + n.getY(i) * d, p.getZ(i) + n.getZ(i) * d);
    }
    geo.computeVertexNormals();
    m.geometry.dispose();
    m.geometry = geo;
  }
  return o.part;
}

export const asset: Asset3d = {
  card: {
    id: "displace", mode: "3d", kind: "part", domain: "general", call: "kit3d.displace",
    summary: "Roughens a part you built with smooth seeded noise: rocks, lumpy organs, rough planets from any shape.",
    aliases: ["roughen", "noise", "lumpy", "rock", "terrain bumps", "irregular", "deform"],
    answers: ["make a rock from a sphere", "make an organ look lumpy and organic", "roughen a smooth shape"],
    anchors: [],
    params: [
      { name: "part", note: "id of an existing part (build it first); its meshes are changed in place" },
      { name: "amount", note: "metres a vertex can move in or out along its normal; keep it under about a quarter of the part's width" },
      { name: "scale", note: "metres across one lump", default: "half the part's size" },
      { name: "seed", note: "same seed gives the same shape", default: "1" },
    ],
    facts: "Returns the part id and keeps the solid closed. Call it once per part: calling it again roughens the already rough shape further.",
    example: "kit3d.capsule({id: 'rock', radius: 0.1, length: 0.28, material: 'rock'}); kit3d.displace({part: 'rock', amount: 0.02, scale: 0.08, seed: 4})",
  },
  build,
  gallery: [
    "kit3d.capsule({id: 'lump', radius: 0.05, length: 0.1}); kit3d.displace({part: 'lump', amount: 0.02, scale: 0.03, seed: 9})",
    "kit3d.lathe({id: 'vase', profile: [[0, 0], [0.05, 0], [0.06, 0.1], [0.03, 0.2], [0, 0.2]]}); kit3d.displace({part: 'vase', amount: 0.004, seed: 2})",
  ],
};
