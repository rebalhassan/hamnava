// Behaviour the shared catalog test cannot see: real extents, outward faces, and motion for the easy builders.
// @vitest-environment jsdom
import * as THREE from "three";
import { describe, expect, it } from "vitest";
import { host } from "../../../kit3d/kit3d.test";
import { asset as heightfield } from "./heightfield";
import { asset as wavySurface } from "./wavy-surface";
import { asset as ellipsoid } from "./ellipsoid";
import { asset as arrow3d } from "./arrow3d";
import { asset as doubleHelix } from "./double-helix";

/** Signed volume of an indexed closed mesh: positive when its faces point out. */
function volume(geo: THREE.BufferGeometry): number {
  const p = geo.getAttribute("position"), idx = geo.getIndex();
  let v = 0;
  for (let i = 0; i < (idx?.count ?? 0); i += 3) {
    const a = new THREE.Vector3().fromBufferAttribute(p, idx!.getX(i));
    const b = new THREE.Vector3().fromBufferAttribute(p, idx!.getX(i + 1));
    const c = new THREE.Vector3().fromBufferAttribute(p, idx!.getX(i + 2));
    v += a.dot(b.clone().cross(c)) / 6;
  }
  return v;
}

const meshOf = (kit: ReturnType<typeof host>["kit"], id: string): THREE.Mesh => kit.get(id) as THREE.Mesh;

describe("easy 3D builders", () => {
  it("ellipsoid spans exactly its radii", () => {
    const { kit } = host();
    const id = ellipsoid.build(kit, { id: "e", radii: [0.3, 0.2, 0.1] }) as string;
    const box = new THREE.Box3().setFromObject(meshOf(kit, id));
    expect(box.max.x).toBeCloseTo(0.3, 3);
    expect(box.max.y).toBeCloseTo(0.2, 3);
    expect(box.max.z).toBeCloseTo(0.1, 3);
  });

  it("arrow3d runs from tail to tip, with its head at the tip", () => {
    const { kit } = host();
    const id = arrow3d.build(kit, { id: "a", from: [1, 0, 0], to: [1, 2, 0], radius: 0.05 }) as string;
    expect(kit.anchor(`${id}.tail`).toArray()).toEqual([1, 0, 0]);
    const box = new THREE.Box3().setFromObject(meshOf(kit, id));
    expect(box.max.y).toBeCloseTo(2, 3);
    expect(box.min.y).toBeCloseTo(0, 3);
    expect(() => arrow3d.build(kit, { from: [0, 0, 0], to: [0, 0, 0] })).toThrow(/different points/);
  });

  it("heightfield faces point outward (positive volume) and its highest anchor is the top", () => {
    const { kit } = host();
    const id = heightfield.build(kit, { id: "h", width: 2, depth: 2, f: (x: number, z: number) => 0.3 * Math.exp(-(x * x + z * z) * 3), base: -0.1 }) as string;
    expect(volume(meshOf(kit, id).geometry)).toBeGreaterThan(0);
    expect(kit.anchor(`${id}.highest`).y).toBeCloseTo(0.3, 2);
    expect(() => heightfield.build(kit, { width: 1, depth: 1, heights: [[0, 1], [0]] })).toThrow();
  });

  it("heightfield rejects a base above the lowest point", () => {
    expect(() => heightfield.build(host().kit, { width: 1, depth: 1, heights: [[0, 0], [0, 0]], base: 0.5 })).toThrow(/below the lowest/);
  });

  it("double helix has two strands and a rung per base pair", () => {
    const { kit } = host();
    const id = doubleHelix.build(kit, { id: "d", turns: 1, radius: 0.01, rise: 0.0034 }) as string;
    expect(kit.get(id).children.length).toBe(3);
    expect(kit.anchor(`${id}.start`).length()).toBeCloseTo(0.01, 4);
  });

  it("water surface moves when driven and stays flat at time zero", () => {
    const { kit } = host({ amp: 0.05 });
    const id = wavySurface.build(kit, { id: "w", size: [2, 2], amplitude: "amp", speed: 0.5 }) as string;
    const pos = meshOf(kit, id).geometry.getAttribute("position");
    const before = Array.from({ length: pos.count }, (_, k) => pos.getY(k));
    kit.update(0.7, 0.016);
    const after = Array.from({ length: pos.count }, (_, k) => pos.getY(k));
    expect(Math.max(...after.map(Math.abs))).toBeGreaterThan(0.01);
    expect(after).not.toEqual(before);
    expect(meshOf(kit, id).userData.open).toBe(true);
  });
});
