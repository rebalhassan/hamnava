// A DNA-like double helix: two sweep strands wound around one axis, joined by rungs at each base pair.
// The strands sit 0.4 of a turn apart (not 0.5), so the grooves are unequal, like B-DNA's major and minor grooves.
// Everything is one group: the group's start and end anchors are the first strand's ends.
import * as THREE from "three";
import { mergeGeometries } from "three/addons/utils/BufferGeometryUtils.js";
import type { Kit3D, Place, Vec3 } from "../../../kit3d/kit3d";
import type { Asset3d } from "../../asset3d";
import { sweepGeometry } from "./sweep";

const BP_PER_TURN = 10.5;
const STRAND_OFFSET = 0.4; // turns between the two strands
const SAMPLES_PER_BP = 8; // strand points per base pair
const STRAND_RADIUS = 0.35; // strand tube radius, as a fraction of the helix radius
const RUNG_RADIUS = 0.12; // rung radius, as a fraction of the helix radius
const MAX_TURNS = 200;

function build(kit: Kit3D, o: Place & { turns?: number; radius?: number; rise?: number } = {}): string {
  const turns = o.turns ?? 2, radius = o.radius ?? 1e-9, rise = o.rise ?? 3.4e-10;
  if (!(turns > 0) || turns > MAX_TURNS) throw new Error(`double-helix turns must be more than 0 and at most ${MAX_TURNS}`);
  if (!(radius > 0) || !Number.isFinite(radius)) throw new Error("double-helix radius must be a positive number of metres: the helix radius (real B-DNA: 1e-9)");
  if (!(rise > 0) || !Number.isFinite(rise)) throw new Error("double-helix rise must be a positive number of metres per base pair (real B-DNA: 3.4e-10)");
  const bps = Math.max(1, Math.round(turns * BP_PER_TURN));
  const angleOf = (bp: number): number => (2 * Math.PI * bp) / BP_PER_TURN;
  const offset = 2 * Math.PI * STRAND_OFFSET;
  const at = (bp: number, phase: number): Vec3 => [
    radius * Math.cos(angleOf(bp) + phase), bp * rise, radius * Math.sin(angleOf(bp) + phase),
  ];

  const samples = bps * SAMPLES_PER_BP;
  const strandPoints = (phase: number): Vec3[] => Array.from({ length: samples + 1 }, (_, k) => at(k / SAMPLES_PER_BP, phase));
  const strandA = strandPoints(0), strandB = strandPoints(offset);
  const segments = Math.min(samples, 400);
  const tube = radius * STRAND_RADIUS;
  const strandGeo = (points: Vec3[]): THREE.BufferGeometry => sweepGeometry(points, points.map(() => tube), segments);

  // Rungs: one thin cylinder per base pair, from strand A to strand B, merged into one geometry.
  const rungs: THREE.BufferGeometry[] = [];
  const rungRadius = radius * RUNG_RADIUS;
  for (let bp = 0; bp <= bps; bp++) {
    const a = new THREE.Vector3(...at(bp, 0)), b = new THREE.Vector3(...at(bp, offset));
    const dir = b.clone().sub(a);
    const len = dir.length();
    const cyl = new THREE.CylinderGeometry(rungRadius, rungRadius, len, 12, 1);
    cyl.applyQuaternion(new THREE.Quaternion().setFromUnitVectors(new THREE.Vector3(0, 1, 0), dir.normalize()));
    cyl.translate((a.x + b.x) / 2, (a.y + b.y) / 2, (a.z + b.z) / 2);
    rungs.push(cyl);
  }
  const rungGeo = mergeGeometries(rungs);
  if (!rungGeo) throw new Error("double-helix could not merge its rungs");

  const first = strandA[0], last = strandA[strandA.length - 1];
  const group = kit.add(new THREE.Group(), o, { anchors: { start: first, end: last } });
  const child = { parent: group, material: o.material, color: o.color };
  kit.mesh(strandGeo(strandA), { ...child, id: `${group}-strand-a` });
  kit.mesh(strandGeo(strandB), { ...child, id: `${group}-strand-b` });
  kit.mesh(rungGeo, { ...child, id: `${group}-rungs` });
  return group;
}

export const asset: Asset3d = {
  card: {
    id: "double-helix", mode: "3d", kind: "part", domain: "biology", call: "kit3d.doubleHelix",
    summary: "A DNA-like double helix: two twisted strands joined by base-pair rungs, with major and minor grooves.",
    aliases: ["dna", "dna helix", "double helix", "b-dna", "dna strand", "nucleic acid"],
    answers: ["show the DNA double helix", "draw base pairs on a DNA strand", "show the major and minor grooves"],
    anchors: [
      { name: "start", note: "the first end of the first strand" },
      { name: "end", note: "the last end of the first strand" },
    ],
    params: [
      { name: "turns", note: "full turns of the helix (about 10.5 base pairs each)", range: [0.1, 200], default: "2" },
      { name: "radius", note: "metres: the helix radius (real B-DNA is about 1e-9)", default: "1e-9" },
      { name: "rise", note: "metres per base pair (real B-DNA is 3.4e-10)", default: "3.4e-10" },
      { name: "id, at, rotate, parent, material, color, explode, xray", note: "placement: metres, degrees, a material preset name" },
    ],
    facts: "Real size in metres: a turn is about 3.4e-9 m tall and 2e-9 m across. Strands sit 0.4 turns apart, so the grooves are unequal. The rungs are the base pairs.",
    example: "kit3d.doubleHelix({id: 'dna', turns: 2, radius: 0.01, rise: 0.0034, material: {preset: 'paint', color: '#4a90d9'}})",
  },
  build,
  gallery: [
    "kit3d.doubleHelix({id: 'short', turns: 0.5, radius: 0.01, rise: 0.0034})",
    "kit3d.doubleHelix({id: 'long', turns: 6, radius: 0.01, rise: 0.0034})",
  ],
};
