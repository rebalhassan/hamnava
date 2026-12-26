// A crystal unit cell, repeated: simple/body/face-centred cubic, rock salt (NaCl) and diamond. Atoms sit at every
// lattice site inside the closed box [0, repeat * a]^3 (shared corner, edge and face atoms counted once), merged
// into one sphere mesh per element, with the cell edges as thin merged cylinders.
import * as THREE from "three";
import { mergeGeometries } from "three/addons/utils/BufferGeometryUtils.js";
import type { Kit3D, Place, Vec3 } from "../../../kit3d/kit3d";
import type { Asset3d } from "../../asset3d";
import { element } from "./cpk";

type Type = "sc" | "bcc" | "fcc" | "nacl" | "diamond";

const FCC: Vec3[] = [[0, 0, 0], [0, 0.5, 0.5], [0.5, 0, 0.5], [0.5, 0.5, 0]];
const shift = (v: Vec3[], d: Vec3): Vec3[] => v.map((p) => [p[0] + d[0], p[1] + d[1], p[2] + d[2]]);

/** Per type: basis atoms (fractions of a, element slot 0 or 1), default a (m), default elements, nearest-neighbour distance / a. */
const TYPES: Record<Type, { basis: [Vec3, number][]; a: number; els: [string, string]; nn: number }> = {
  sc: { basis: [[[0, 0, 0], 0]], a: 3.35e-10, els: ["Po", "Po"], nn: 1 },
  bcc: { basis: [[[0, 0, 0], 0], [[0.5, 0.5, 0.5], 0]], a: 2.87e-10, els: ["Fe", "Fe"], nn: Math.sqrt(3) / 2 },
  fcc: { basis: FCC.map((p): [Vec3, number] => [p, 0]), a: 3.61e-10, els: ["Cu", "Cu"], nn: Math.SQRT1_2 },
  nacl: { basis: [...FCC.map((p): [Vec3, number] => [p, 0]), ...shift(FCC, [0.5, 0, 0]).map((p): [Vec3, number] => [p, 1])], a: 5.64e-10, els: ["Na", "Cl"], nn: 0.5 },
  diamond: { basis: [...FCC.map((p): [Vec3, number] => [p, 0]), ...shift(FCC, [0.25, 0.25, 0.25]).map((p): [Vec3, number] => [p, 1])], a: 3.567e-10, els: ["C", "C"], nn: Math.sqrt(3) / 4 },
};

/** Atom sites (in units of a) inside the closed box [0, repeat]^3, each once, with its element slot. */
export function latticeSites(type: Type, repeat: number): { p: Vec3; slot: number }[] {
  const seen = new Set<string>();
  const out: { p: Vec3; slot: number }[] = [];
  for (let i = -1; i <= repeat; i++) for (let j = -1; j <= repeat; j++) for (let k = -1; k <= repeat; k++) {
    for (const [b, slot] of TYPES[type].basis) {
      const p: Vec3 = [i + b[0], j + b[1], k + b[2]];
      if (p.some((c) => c > repeat + 1e-9 || c < -1e-9)) continue;
      const key = p.map((c) => Math.round(c * 1000)).join(",");
      if (seen.has(key)) continue;
      seen.add(key);
      out.push({ p, slot });
    }
  }
  return out;
}

function build(kit: Kit3D, o: Place & { type?: Type; a?: number; repeat?: number; elements?: [string, string] } = {}): string {
  const type = o.type ?? "nacl";
  const spec = TYPES[type];
  if (!spec) throw new Error(`lattice type "${String(type)}" unknown: use sc, bcc, fcc, nacl or diamond`);
  const a = kit.value(o.a, spec.a);
  if (!(a > 0)) throw new Error("lattice a must be a positive cell edge in metres, like 5.64e-10");
  const repeat = Math.round(kit.value(o.repeat, 1));
  if (repeat < 1 || repeat > 4) throw new Error("lattice repeat must be a whole number from 1 to 4: cells along each axis");
  const els = o.elements ?? spec.els;
  if (!Array.isArray(els) || els.length < 1) throw new Error("lattice elements must be [symbol, symbol], like ['Na', 'Cl']");
  const names: [string, string] = [els[0], els[1] ?? els[0]];
  names.forEach(element);
  const n = repeat * a;
  const group = kit.group({ ...o, anchors: { origin: [0, 0, 0], corner: [n, n, n], ...o.anchors } });

  const radius = (slot: number) => Math.min(0.3 * element(names[slot]).vdw, 0.4 * spec.nn * a);
  const spheres = new Map<string, THREE.BufferGeometry[]>();
  const sites = latticeSites(type, repeat);
  // Fewer facets per atom as the crystal grows, so a 4x4x4 cell stays light enough to draw live.
  const [ws, hs] = sites.length > 200 ? [10, 7] : sites.length > 60 ? [14, 10] : [20, 14];
  for (const { p, slot } of sites) {
    const g = new THREE.SphereGeometry(radius(slot), ws, hs);
    g.deleteAttribute("uv");
    g.translate(p[0] * a, p[1] * a, p[2] * a);
    spheres.set(names[slot], [...(spheres.get(names[slot]) ?? []), g]);
  }
  for (const [el, geos] of spheres) {
    kit.mesh(mergeGeometries(geos, false), { id: `${group}_${el}`, parent: group, material: { preset: "paint", color: element(el).color } });
  }

  // Cell edges: one thin cylinder per grid line, along each axis.
  const edges: THREE.BufferGeometry[] = [];
  for (let u = 0; u <= repeat; u++) for (let v = 0; v <= repeat; v++) {
    for (const axis of [0, 1, 2]) {
      const g = new THREE.CylinderGeometry(0.012 * a, 0.012 * a, n, 8, 1, false);
      g.deleteAttribute("uv");
      if (axis === 0) g.rotateZ(Math.PI / 2); else if (axis === 2) g.rotateX(Math.PI / 2);
      const pos: Vec3 = axis === 0 ? [n / 2, u * a, v * a] : axis === 1 ? [u * a, n / 2, v * a] : [u * a, v * a, n / 2];
      g.translate(...pos);
      edges.push(g);
    }
  }
  kit.mesh(mergeGeometries(edges, false), { id: `${group}_edges`, parent: group, material: { preset: "paint", color: "#c9ced6" } });
  return group;
}

export const asset: Asset3d = {
  card: {
    id: "lattice", mode: "3d", kind: "part", domain: "chemistry", call: "kit3d.lattice",
    summary: "A crystal unit cell, repeated: simple, body- or face-centred cubic, rock salt (NaCl) or diamond.",
    aliases: ["unit cell", "crystal structure", "NaCl crystal", "fcc", "bcc", "salt crystal"],
    answers: ["show the structure of table salt", "what is a face-centred cubic cell", "draw a diamond crystal lattice"],
    anchors: [{ name: "origin", note: "the corner at 0, 0, 0" }, { name: "corner", note: "the far corner, repeat * a along each axis" }],
    params: [
      { name: "type", note: "'sc', 'bcc', 'fcc', 'nacl' or 'diamond'", default: "nacl" },
      { name: "a", note: "cell edge, metres", default: "real value per type (nacl 5.64e-10)" },
      { name: "repeat", note: "cells along each axis", range: [1, 4], default: "1" },
      { name: "elements", note: "[first, second] symbols; diamond with two is zincblende" },
      { name: "id, at, rotate, parent, explode, xray, anchors", note: "placement: metres, degrees" },
    ],
    facts: "Atoms at every site in the closed cell, shared corners counted once: fcc 14 atoms (8 corners + 6 faces), bcc 9, sc 8, NaCl 14 Na + 13 Cl, diamond 18.",
    example: "kit3d.lattice({id: 'salt', type: 'nacl'})",
  },
  build,
  gallery: [
    "kit3d.lattice({id: 'fcc', type: 'fcc', repeat: 2})",
    "kit3d.lattice({id: 'dia', type: 'diamond', repeat: 1})",
    "kit3d.lattice({id: 'big', type: 'nacl', repeat: 4, elements: ['K', 'Br']})",
  ],
};
