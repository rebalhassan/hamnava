// @vitest-environment jsdom
// Checks the science builders' physics and chemistry that the shared catalog test cannot see.
import * as THREE from "three";
import { describe, expect, it } from "vitest";
import { runChunk } from "../../../chunk";
import { host } from "../../../kit3d/kit3d.test";
import { strict } from "../../../nearest";
import { assetKit3dApi } from "../../api3d";
import { ELEMENTS } from "./cpk";
import { traceFieldLines } from "./field-lines";
import { latticeSites } from "./lattice";
import { ribbonGeometry } from "./ribbon";
import { sampleOrbital } from "./electron-cloud";

function run(code: string) {
  const h = host({ speed: 1 });
  const api = strict(assetKit3dApi(h.kit), "kit3d part");
  const error = runChunk(code, { kit3d: api, THREE, param: () => undefined, params: { speed: 1 }, onFrame: () => undefined, state: {} });
  expect(error).toBeNull();
  return h.kit;
}

describe("science builders", () => {
  it("water has O-H 0.96 A and H-O-H 104.5 degrees, with two inferred bonds", () => {
    const kit = run(`kit3d.ballStick({id: 'w', atoms: [{el:'O',at:[0,0,0]},{el:'H',at:[0.7596e-10,0.5871e-10,0]},{el:'H',at:[-0.7596e-10,0.5871e-10,0]}]})`);
    const o = kit.anchor("w.atom0"), h1 = kit.anchor("w.atom1"), h2 = kit.anchor("w.atom2");
    expect(h1.distanceTo(o)).toBeCloseTo(0.96e-10, 12);
    const angle = (h1.clone().sub(o).angleTo(h2.clone().sub(o)) * 180) / Math.PI;
    expect(angle).toBeGreaterThan(104.4);
    expect(angle).toBeLessThan(104.6);
    const bonds = kit.get("w_bonds") as THREE.Mesh; // two single sticks: 2 * (12 sides * 4 + 2 cap centres...) vertices
    expect(bonds.geometry.getAttribute("position").count).toBe(2 * new THREE.CylinderGeometry(1, 1, 1, 12, 1, false).getAttribute("position").count);
  });

  it("double and triple bonds draw two and three sticks", () => {
    const one = new THREE.CylinderGeometry(1, 1, 1, 12, 1, false).getAttribute("position").count;
    const kit = run(`kit3d.ballStick({id: 'a', atoms: [{el:'C',at:[0,0,0]},{el:'C',at:[1.2e-10,0,0]}], bonds: [[0,1,3]]})`);
    expect((kit.get("a_bonds") as THREE.Mesh).geometry.getAttribute("position").count).toBe(3 * one);
  });

  it("space fill uses the full van der Waals radius and CPK colour", () => {
    const kit = run(`kit3d.ballStick({id: 'o', style: 'spaceFill', atoms: [{el:'O',at:[0,0,0]}]})`);
    const mesh = kit.get("o_O") as THREE.Mesh;
    mesh.geometry.computeBoundingBox();
    expect(mesh.geometry.boundingBox!.max.x).toBeCloseTo(152e-12, 14);
    expect(ELEMENTS.O.color).toBe("#ff0d0d");
  });

  it("closed-cell atom counts: fcc 14 (shared corners once), bcc 9, sc 8, NaCl 14 Na + 13 Cl, diamond 18", () => {
    expect(latticeSites("fcc", 1)).toHaveLength(14);
    expect(latticeSites("bcc", 1)).toHaveLength(9);
    expect(latticeSites("sc", 1)).toHaveLength(8);
    const nacl = latticeSites("nacl", 1);
    expect(nacl.filter((s) => s.slot === 0)).toHaveLength(14);
    expect(nacl.filter((s) => s.slot === 1)).toHaveLength(13);
    expect(latticeSites("diamond", 1)).toHaveLength(18);
    expect(latticeSites("sc", 2)).toHaveLength(27);
  });

  it("the lattice far corner is repeat * a away", () => {
    const kit = run(`kit3d.lattice({id: 'l', type: 'nacl', repeat: 2})`);
    expect(kit.anchor("l.corner").distanceTo(kit.anchor("l.origin"))).toBeCloseTo(Math.sqrt(3) * 2 * 5.64e-10, 15);
  });

  it("a ribbon with an arrow is 1.8 times as wide at the shoulder and ends in a point, as an outward solid", () => {
    const geo = ribbonGeometry([[0, 0, 0], [0.5, 0, 0], [1, 0, 0]], 0.1, 0.02, true, 0, 40);
    geo.computeBoundingBox();
    expect(geo.boundingBox!.max.y - geo.boundingBox!.min.y).toBeCloseTo(0.18, 5);
    // Signed volume is positive when every face points outward.
    const p = geo.getAttribute("position"), idx = geo.getIndex()!;
    let vol = 0;
    const a = new THREE.Vector3(), b = new THREE.Vector3(), c = new THREE.Vector3();
    for (let i = 0; i < idx.count; i += 3) vol += a.fromBufferAttribute(p, idx.getX(i)).dot(b.fromBufferAttribute(p, idx.getX(i + 1)).cross(c.fromBufferAttribute(p, idx.getX(i + 2)))) / 6;
    expect(vol).toBeGreaterThan(0);
  });

  const opts = { perUnit: 8, span: 1, step: 1 / 300, seedRadius: 0.04, hitRadius: 0.05, maxSteps: 1500 };
  it("a field line from +q along the axis ends at the nearby -q", () => {
    const lines = traceFieldLines([{ at: [-0.2, 0, 0], q: 1 }, { at: [0.2, 0, 0], q: -1 }], opts);
    const ends = lines.map((l) => l[l.length - 1]);
    const hits = ends.filter((e) => Math.hypot(e[0] - 0.2, e[1], e[2]) < 0.06);
    expect(hits.length).toBeGreaterThanOrEqual(3);
    expect(lines.length).toBe(8);
  });

  it("lines leave a lone positive charge radially and stop at the box", () => {
    const lines = traceFieldLines([{ at: [0, 0, 0], q: 1 }], opts);
    for (const l of lines) expect(Math.hypot(...l[l.length - 1])).toBeGreaterThan(0.95);
  });

  it("a 1s cloud has mean radius 1.5 a0; a 2p cloud has a node plane and lobes of opposite sign", () => {
    const s = sampleOrbital("1s", 6000, 5);
    let sum = 0;
    for (let i = 0; i < 6000; i++) sum += Math.hypot(s.pos[3 * i], s.pos[3 * i + 1], s.pos[3 * i + 2]);
    expect(sum / 6000).toBeGreaterThan(1.42);
    expect(sum / 6000).toBeLessThan(1.58);
    const p = sampleOrbital("2p", 3000, 5);
    for (let i = 0; i < 3000; i++) expect(Math.sign(p.pos[3 * i + 2]) * p.sign[i]).toBeGreaterThanOrEqual(0);
    expect(sampleOrbital("1s", 100, 5).pos).toEqual(sampleOrbital("1s", 100, 5).pos);
  });
});
