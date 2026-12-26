// A molecule from a list of atoms: ball-and-stick or space-filling, CPK colours and real van der Waals sizes.
// Atoms of one element share one merged sphere mesh and all bonds share one cylinder mesh (double/triple bonds
// are parallel sticks), so a large molecule stays well under the part limit. Bonds are inferred when omitted.
import * as THREE from "three";
import { mergeGeometries } from "three/addons/utils/BufferGeometryUtils.js";
import type { Kit3D, Place, Vec3 } from "../../../kit3d/kit3d";
import type { Asset3d } from "../../asset3d";
import { element } from "./cpk";

interface Atom { el: string; at: Vec3; name?: string }
type Bond = [number, number, number?];

const BALL = 0.3; // ball-and-stick sphere radius as a fraction of the van der Waals radius
const SLACK = 1.2; // inferred bond: distance below this times the sum of covalent radii

const finite3 = (v: unknown): v is Vec3 => Array.isArray(v) && v.length === 3 && v.every((n) => typeof n === "number" && Number.isFinite(n));

/** Bonds inferred from distances: a pair closer than 1.2 * (covalent_i + covalent_j). */
export function inferBonds(atoms: Atom[]): Bond[] {
  const out: Bond[] = [];
  for (let i = 0; i < atoms.length; i++) {
    for (let j = i + 1; j < atoms.length; j++) {
      const d = new THREE.Vector3(...atoms[i].at).distanceTo(new THREE.Vector3(...atoms[j].at));
      if (d > 0 && d < SLACK * (element(atoms[i].el).covalent + element(atoms[j].el).covalent)) out.push([i, j, 1]);
    }
  }
  return out;
}

/** A closed cylinder from a to b, `radius` thick. */
function stick(a: THREE.Vector3, b: THREE.Vector3, radius: number): THREE.BufferGeometry {
  const len = a.distanceTo(b);
  const g = new THREE.CylinderGeometry(radius, radius, len, 12, 1, false);
  const q = new THREE.Quaternion().setFromUnitVectors(new THREE.Vector3(0, 1, 0), b.clone().sub(a).normalize());
  g.applyMatrix4(new THREE.Matrix4().compose(a.clone().add(b).multiplyScalar(0.5), q, new THREE.Vector3(1, 1, 1)));
  g.deleteAttribute("uv");
  return g;
}

function build(kit: Kit3D, o: Place & { atoms?: Atom[]; bonds?: Bond[]; style?: "ballStick" | "spaceFill" } = {}): string {
  const atoms = o.atoms;
  if (!Array.isArray(atoms) || atoms.length === 0) throw new Error("ballStick needs atoms: [{el: 'O', at: [x, y, z]}, ...] with positions in metres");
  atoms.forEach((a, i) => {
    if (!a || typeof a.el !== "string") throw new Error(`ballStick atom ${i} needs el, an element symbol like 'C'`);
    element(a.el);
    if (!finite3(a.at)) throw new Error(`ballStick atom ${i} needs at: [x, y, z] in metres`);
  });
  const style = o.style ?? "ballStick";
  if (style !== "ballStick" && style !== "spaceFill") throw new Error("ballStick style must be 'ballStick' or 'spaceFill'");
  const bonds = o.bonds ?? inferBonds(atoms);
  for (const b of bonds) {
    if (!Array.isArray(b) || !Number.isInteger(b[0]) || !Number.isInteger(b[1]) || !atoms[b[0]] || !atoms[b[1]] || b[0] === b[1]) {
      throw new Error(`ballStick bond ${JSON.stringify(b)} must be [i, j, order?] with two different atom indices below ${atoms.length}`);
    }
    if (b[2] !== undefined && ![1, 2, 3].includes(b[2])) throw new Error("ballStick bond order must be 1, 2 or 3");
  }
  const radius = (a: Atom) => element(a.el).vdw * (style === "spaceFill" ? 1 : BALL);
  const anchors: Record<string, Vec3> = {};
  atoms.forEach((a, i) => { anchors[`atom${i}`] = a.at; if (a.name) anchors[a.name] = a.at; });
  const group = kit.group({ ...o, anchors: { ...anchors, ...o.anchors } });

  const byElement = new Map<string, THREE.BufferGeometry[]>();
  for (const a of atoms) {
    const g = new THREE.SphereGeometry(radius(a), 24, 16);
    g.deleteAttribute("uv");
    g.translate(...a.at);
    byElement.set(a.el, [...(byElement.get(a.el) ?? []), g]);
  }
  for (const [el, geos] of byElement) {
    kit.mesh(mergeGeometries(geos, false), { id: `${group}_${el}`, parent: group, material: { preset: "paint", color: element(el).color } });
  }

  if (style === "ballStick" && bonds.length > 0) {
    const stickR = 0.3 * Math.min(...atoms.map(radius)); // thin against the smallest ball
    const sticks: THREE.BufferGeometry[] = [];
    for (const [i, j, order = 1] of bonds) {
      const a = new THREE.Vector3(...atoms[i].at), b = new THREE.Vector3(...atoms[j].at);
      const dir = b.clone().sub(a).normalize();
      // Parallel sticks sit side by side along a direction square to the bond.
      const side = new THREE.Vector3().crossVectors(dir, Math.abs(dir.y) < 0.9 ? new THREE.Vector3(0, 1, 0) : new THREE.Vector3(1, 0, 0)).normalize();
      const r = order === 1 ? stickR : stickR * 0.6, gap = r * 2.4;
      for (let k = 0; k < order; k++) {
        const shift = side.clone().multiplyScalar((k - (order - 1) / 2) * gap);
        sticks.push(stick(a.clone().add(shift), b.clone().add(shift), r));
      }
    }
    kit.mesh(mergeGeometries(sticks, false), { id: `${group}_bonds`, parent: group, material: { preset: "paint", color: "#b8bcc4" } });
  }
  return group;
}

const WATER = "[{el: 'O', at: [0, 0, 0], name: 'oxygen'}, {el: 'H', at: [0.7596e-10, 0.5871e-10, 0]}, {el: 'H', at: [-0.7596e-10, 0.5871e-10, 0]}]";

export const asset: Asset3d = {
  card: {
    id: "ball-stick", mode: "3d", kind: "part", domain: "chemistry", call: "kit3d.ballStick",
    summary: "A molecule from atoms and bonds in CPK colours: ball-and-stick or space-filling.",
    aliases: ["molecule", "ball and stick", "space filling", "CPK model", "atoms and bonds", "water molecule"],
    answers: ["show a water molecule", "draw methane or CO2 as atoms and bonds", "make a space-filling model"],
    anchors: [{ name: "atom0", note: "first atom (atom1, atom2 ... in list order, or its name)" }],
    params: [
      { name: "atoms", note: "[{el: 'C', at: [x, y, z], name?}] metres, el a symbol such as H C N O" },
      { name: "bonds", note: "[[i, j, order?]] atom indices, order 1-3; omitted: inferred from distance" },
      { name: "style", note: "'ballStick' (balls 0.3 * vdW radius) or 'spaceFill' (full vdW radius)", default: "ballStick" },
      { name: "id, at, rotate, parent, explode, xray, anchors", note: "placement: metres, degrees" },
    ],
    facts: "Real scale: bond lengths are ~1e-10 m. Colours are CPK (H white, C grey, N blue, O red). Water: O-H 0.96e-10 m, H-O-H 104.5 degrees.",
    example: `kit3d.ballStick({id: 'water', atoms: ${WATER}})`,
  },
  build,
  gallery: [
    `kit3d.ballStick({id: 'water-fill', style: 'spaceFill', atoms: ${WATER}})`,
    "kit3d.ballStick({id: 'co2', atoms: [{el: 'C', at: [0, 0, 0]}, {el: 'O', at: [1.16e-10, 0, 0]}, {el: 'O', at: [-1.16e-10, 0, 0]}], bonds: [[0, 1, 2], [0, 2, 2]]})",
    "kit3d.ballStick({id: 'n2', atoms: [{el: 'N', at: [0, 0, 0]}, {el: 'N', at: [1.098e-10, 0, 0]}]})",
  ],
};
