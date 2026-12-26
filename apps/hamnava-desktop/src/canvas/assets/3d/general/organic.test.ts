// @vitest-environment jsdom
// Behaviour the shared catalog test cannot see: blob surface quality, displace determinism, branch size.
import * as THREE from "three";
import { describe, expect, it } from "vitest";
import { openEdges, host } from "../../../kit3d/kit3d.test";
import { blobGeometry } from "./blob";
import { branchGeometry } from "./branch";
import { asset as displace } from "./displace";
import { asset as layered } from "./layered-sphere";
import { asset as planet } from "./planet";

const volume = (g: THREE.BufferGeometry): number => {
  const p = g.getAttribute("position"), idx = g.getIndex()!;
  let v = 0;
  const a = new THREE.Vector3(), b = new THREE.Vector3(), c = new THREE.Vector3();
  for (let i = 0; i < idx.count; i += 3) v += a.fromBufferAttribute(p, idx.getX(i)).dot(b.fromBufferAttribute(p, idx.getX(i + 1)).cross(c.fromBufferAttribute(p, idx.getX(i + 2))));
  return v / 6;
};

describe("organic builders", () => {
  it("a lone blob ball is a closed sphere of radius r, facing outward", () => {
    const g = blobGeometry([{ at: [0, 0, 0], r: 0.1 }], 48, 1);
    expect(openEdges(g)).toBe(0);
    expect(volume(g)).toBeGreaterThan(0.9 * (4 / 3) * Math.PI * 0.001);
    expect(volume(g)).toBeLessThan(1.1 * (4 / 3) * Math.PI * 0.001);
  });
  it("merged balls stay closed and displace is deterministic and closed", () => {
    expect(openEdges(blobGeometry([{ at: [0, 0, 0], r: 0.05 }, { at: [0.06, 0, 0], r: 0.04 }, { at: [0, 0, 0], r: 0.05 }], 40, 2))).toBe(0);
    const shape = (seed: number) => {
      const { kit } = host();
      const id = kit.lathe({ id: "p", profile: [[0, -0.1], [0.1, 0], [0, 0.1]] });
      displace.build(kit, { part: id, amount: 0.02, seed });
      return (kit.get(id) as THREE.Mesh).geometry;
    };
    const a = shape(3), b = shape(3), c = shape(4);
    expect(openEdges(a)).toBe(0);
    expect(Array.from(a.getAttribute("position").array)).toEqual(Array.from(b.getAttribute("position").array));
    expect(Array.from(a.getAttribute("position").array)).not.toEqual(Array.from(c.getAttribute("position").array));
  });
  it("branch is closed and bounded; planet and layered sphere build closed parts", () => {
    const g = branchGeometry({ depth: 6, length: 0.1, radius: 0.005, angle: 0.5, ratio: 0.75, seed: 1 });
    expect(openEdges(g)).toBe(0);
    expect(g.getAttribute("position").count).toBeLessThan(120000);
    const { kit } = host();
    for (const n of ["sun", "saturn", "earth", "moon"]) planet.build(kit, { id: n, name: n });
    layered.build(kit, { id: "e" });
    kit.root.traverse((m) => { if (m instanceof THREE.Mesh) expect(openEdges(m.geometry), m.name).toBe(0); });
    expect(() => kit.anchor("e.crust")).not.toThrow();
  }, 20_000); // builds three heavy shapes; slow under a full parallel run
});
