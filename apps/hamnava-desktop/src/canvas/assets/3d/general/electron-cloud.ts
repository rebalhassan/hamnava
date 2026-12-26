// An electron cloud: points sampled from a hydrogen-like orbital's probability density |psi|^2 (n up to 3).
// Radius and direction are drawn by seeded rejection sampling (r^2 R^2 in radius, |Y|^2 over the sphere), so the
// cloud has the right shells, nodes and lobes. Points are coloured by the sign of psi; a tiny nucleus is part one.
import * as THREE from "three";
import type { Kit3D, Place, Vec3 } from "../../../kit3d/kit3d";
import { rng } from "../../../kit3d/vendor/lab-kit.js";
import type { Asset3d } from "../../asset3d";

/** The Bohr radius, metres: the length unit of hydrogen orbitals. */
export const BOHR = 5.29177e-11;
const MAX_COUNT = 20000;

type Angular = (x: number, y: number, z: number) => number; // on the unit sphere
const ANGULAR: Record<string, Angular> = {
  s: () => 1,
  p: (_x, _y, z) => z, pz: (_x, _y, z) => z, px: (x) => x, py: (_x, y) => y,
  d: (_x, _y, z) => 3 * z * z - 1, dz2: (_x, _y, z) => 3 * z * z - 1,
  dxz: (x, _y, z) => x * z, dyz: (_x, y, z) => y * z, dxy: (x, y) => x * y, "dx2-y2": (x, y) => x * x - y * y,
};
/** Radial functions (unnormalised) in Bohr radii, by n and l. */
const RADIAL: Record<string, (r: number) => number> = {
  "10": (r) => Math.exp(-r),
  "20": (r) => (2 - r) * Math.exp(-r / 2),
  "21": (r) => r * Math.exp(-r / 2),
  "30": (r) => (27 - 18 * r + 2 * r * r) * Math.exp(-r / 3),
  "31": (r) => r * (6 - r) * Math.exp(-r / 3),
  "32": (r) => r * r * Math.exp(-r / 3),
};

/** Splits "2p", "3dxy", "3dx2-y2" into n, l and the angular shape's name. */
export function parseOrbital(name: string): { n: number; l: number; shape: string } {
  const m = /^([1-3])(s|p|d)(x|y|z|xz|yz|xy|z2|x2-y2)?$/.exec(String(name));
  const l = m ? "spd".indexOf(m[2]) : -1;
  if (!m || l >= Number(m[1]) || (m[2] === "s" && m[3]) || (m[2] === "p" && m[3] && m[3].length > 1) || (m[2] === "d" && m[3] && /^[xyz]$/.test(m[3]))) {
    throw new Error(`electronCloud orbital "${String(name)}" unknown: use 1s, 2s, 2p (or 2px/2py/2pz), 3s, 3p, 3d (or 3dz2/3dxz/3dyz/3dxy/3dx2-y2)`);
  }
  return { n: Number(m[1]), l, shape: m[3] ? m[2] + m[3] : m[2] };
}

/** `count` samples of |psi|^2 as positions in Bohr radii with the sign of psi at each. */
export function sampleOrbital(orbital: string, count: number, seed: number): { pos: Float32Array; sign: Int8Array } {
  const { n, l, shape } = parseOrbital(orbital);
  const R = RADIAL[`${n}${l}`], Y = ANGULAR[shape];
  const rand = rng(seed);
  const reach = 4.5 * n * n + 6;
  let rMax = 0;
  for (let i = 1; i <= 2000; i++) rMax = Math.max(rMax, ((i / 2000) * reach) ** 2 * R((i / 2000) * reach) ** 2);
  let yMax = 0;
  for (let i = 0; i < 4000; i++) { const d = randomDirection(rand); yMax = Math.max(yMax, Y(...d) ** 2); }
  const pos = new Float32Array(count * 3), sign = new Int8Array(count);
  let made = 0;
  for (let tries = 0; made < count && tries < count * 20000; tries++) {
    const r = rand() * reach, w = R(r);
    if (rand() * rMax * 1.05 > r * r * w * w) continue;
    const d = randomDirection(rand), y = Y(...d);
    if (rand() * yMax * 1.05 > y * y) continue;
    pos.set([d[0] * r, d[1] * r, d[2] * r], made * 3);
    sign[made++] = w * y >= 0 ? 1 : -1;
  }
  return { pos: pos.subarray(0, made * 3), sign: sign.subarray(0, made) };
}

function randomDirection(rand: () => number): Vec3 {
  const z = 2 * rand() - 1, a = 2 * Math.PI * rand(), s = Math.sqrt(1 - z * z);
  return [s * Math.cos(a), s * Math.sin(a), z];
}

function build(kit: Kit3D, o: Place & { orbital?: string; count?: number; seed?: number; scale?: number } = {}): string {
  const orbital = o.orbital ?? "1s";
  parseOrbital(orbital);
  const count = Math.round(kit.value(o.count, 4000));
  if (!(count >= 1)) throw new Error("electronCloud count must be a number of points from 1 to 20000");
  const scale = kit.value(o.scale, 1);
  if (!(scale > 0)) throw new Error("electronCloud scale must be a positive multiplier of real size, like 1");
  const unit = BOHR * scale;
  const { pos, sign } = sampleOrbital(orbital, Math.min(count, MAX_COUNT), Math.round(kit.value(o.seed, 1)));
  for (let i = 0; i < pos.length; i++) pos[i] *= unit;
  const colors = new Float32Array(sign.length * 3);
  const plus = new THREE.Color("#ff7a45"), minus = new THREE.Color("#4aa3ff");
  sign.forEach((s, i) => (s > 0 ? plus : minus).toArray(colors, i * 3));
  const geo = new THREE.BufferGeometry();
  geo.setAttribute("position", new THREE.BufferAttribute(pos, 3));
  geo.setAttribute("color", new THREE.BufferAttribute(colors, 3));

  const nucleus = new THREE.SphereGeometry(0.06 * unit, 16, 12);
  nucleus.deleteAttribute("uv");
  const id = kit.mesh(nucleus, { ...o, material: o.material ?? { preset: "paint", color: "#f2f2f2" } }, { anchors: { nucleus: [0, 0, 0] } });
  const points = new THREE.Points(geo, new THREE.PointsMaterial({ size: 0.05 * unit, vertexColors: true, transparent: true, opacity: 0.8, depthWrite: false }));
  kit.add(points, { id: `${id}_cloud`, parent: id });
  return id;
}

export const asset: Asset3d = {
  card: {
    id: "electron-cloud", mode: "3d", kind: "part", domain: "chemistry", call: "kit3d.electronCloud",
    summary: "A hydrogen-like orbital as a cloud of points sampled from |psi|^2, with a nucleus: s, p and d shapes.",
    aliases: ["atomic orbital", "electron density", "probability cloud", "s orbital", "p orbital", "d orbital"],
    answers: ["show the 1s orbital of hydrogen", "what does a p orbital look like", "draw the electron cloud of an atom"],
    anchors: [{ name: "nucleus", note: "the centre" }],
    params: [
      { name: "orbital", note: "'1s' '2s' '2p' '3s' '3p' '3d'; also 2px/2py/2pz, 3dz2/3dxz/3dyz/3dxy/3dx2-y2", default: "1s" },
      { name: "count", note: "points", range: [1, 20000], default: "4000" },
      { name: "seed", note: "integer: same seed, same cloud", default: "1" },
      { name: "scale", note: "multiplier of real size (Bohr radius 5.29e-11 m)", default: "1" },
      { name: "id, at, rotate, parent, explode, xray, anchors", note: "placement: metres, degrees" },
    ],
    facts: "Hydrogen-like (Z = 1) densities, sizes in Bohr radii: 1s peaks at 1 a0; 2s has one radial node at 2 a0; p orbitals have two lobes of opposite sign (orange +, blue -) and a node plane.",
    example: "kit3d.electronCloud({id: 'p', orbital: '2p', count: 6000, seed: 3})",
  },
  build,
  gallery: [
    "kit3d.electronCloud({id: 's1', orbital: '1s'})",
    "kit3d.electronCloud({id: 'd', orbital: '3dxy', count: 12000, scale: 2})",
    "kit3d.electronCloud({id: 's3', orbital: '3s', count: 20000})",
  ],
};
