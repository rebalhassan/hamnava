// @vitest-environment jsdom
// Behaviour of the motion builders, stepped through kit.update like kit3d's mechanism tests.
import * as THREE from "three";
import { describe, expect, it } from "vitest";
import { runChunk } from "../../../chunk";
import { strict } from "../../../nearest";
import { host } from "../../../kit3d/kit3d.test";
import type { Kit3D } from "../../../kit3d/kit3d";
import { assetKit3dApi } from "../../api3d";
import { pathCurve } from "./follow";
import { pulseShape } from "./pulse";

function scene(code: string): { kit: Kit3D; error: string | null } {
  const h = host();
  const api = strict(assetKit3dApi(h.kit), "kit3d part");
  return { kit: h.kit, error: runChunk(code, { kit3d: api, THREE }) };
}
const DT = 1 / 120;
const step = (kit: Kit3D, seconds: number, each?: (t: number) => void): void => {
  const n = Math.round(seconds / DT);
  for (let i = 1; i <= n; i++) { kit.update(i * DT, DT); each?.(i * DT); }
};
const at = (kit: Kit3D, id: string): THREE.Vector3 => kit.get(id).position.clone();

describe("motion builders", () => {
  it("an orbit returns to its start after one period and is faster at periapsis", () => {
    const { kit, error } = scene("kit3d.box({id: 'sun', size: [0.1, 0.1, 0.1]}); kit3d.box({id: 'p', size: [0.02, 0.02, 0.02]}); kit3d.orbit({part: 'p', around: 'sun', a: 1, e: 0.5, period: 6})");
    expect(error).toBeNull();
    kit.update(0, 0); // a frame applies the pose set at drive time
    const start = at(kit, "p");
    expect(start.x).toBeCloseTo(0.5, 6); // periapsis at a (1 - e), on +x
    let prev = start, speedPeri = 0, speedApo = 0, apo = 0;
    const areaRate: number[] = [];
    step(kit, 6, (t) => {
      const now = at(kit, "p"), v = now.distanceTo(prev) / DT;
      if (t < 0.2) speedPeri = Math.max(speedPeri, v);
      if (Math.abs(t - 3) < 0.1) { speedApo = v; apo = now.x; }
      areaRate.push(Math.abs(prev.x * now.z - prev.z * now.x) / 2 / DT); // swept area per second about the sun
      prev = now;
    });
    expect(at(kit, "p").distanceTo(start)).toBeLessThan(2e-3);
    expect(apo).toBeCloseTo(-1.5, 1);
    expect(speedPeri).toBeGreaterThan(speedApo * 2.5); // (1+e)/(1-e) = 3
    const mean = areaRate.reduce((a, b) => a + b, 0) / areaRate.length;
    for (const r of areaRate) expect(Math.abs(r - mean) / mean).toBeLessThan(0.03); // equal areas in equal times
  });

  it("an undamped oscillator keeps its amplitude within 1% over 10 periods", () => {
    const { kit, error } = scene("kit3d.box({id: 'm', size: [0.1, 0.1, 0.1]}); kit3d.oscillator({part: 'm', mass: 1, k: 39.4784176, damping: 0, amplitude: 0.1})"); // period 1 s
    expect(error).toBeNull();
    let peak = 0, late = 0;
    step(kit, 10, (t) => { const x = Math.abs(at(kit, "m").x); peak = Math.max(peak, x); if (t > 9) late = Math.max(late, x); });
    expect(peak).toBeLessThan(0.1 * 1.01);
    expect(late).toBeGreaterThan(0.1 * 0.99);
  });

  it("a damped oscillator settles at its rest place", () => {
    const { kit } = scene("kit3d.box({id: 'm', size: [0.1, 0.1, 0.1], at: [0, 1, 0]}); kit3d.oscillator({part: 'm', along: 'y', k: 40, damping: 4, amplitude: 0.1})");
    step(kit, 8);
    expect(at(kit, "m").y).toBeCloseTo(1, 3);
  });

  it("follow covers the path length at the stated speed", () => {
    const pts: [number, number, number][] = [[0, 0, 0], [1, 0, 0], [1, 1, 0], [2, 1, 1]];
    const { kit, error } = scene(`kit3d.box({id: 'c', size: [0.05, 0.05, 0.05]}); kit3d.follow({part: 'c', points: ${JSON.stringify(pts)}, speed: 0.5, align: true})`);
    expect(error).toBeNull();
    const { curve } = pathCurve(pts.map((p) => new THREE.Vector3(...p)), false);
    const L = curve.getLength();
    step(kit, L / 0.5 / 2);
    expect(at(kit, "c").distanceTo(curve.getPointAt(0.5))).toBeLessThan(0.02);
    step(kit, L / 0.5 / 2 + 1); // past the end it stops there
    expect(at(kit, "c").distanceTo(new THREE.Vector3(2, 1, 1))).toBeLessThan(1e-3);
    const dir = new THREE.Vector3(1, 0, 0).applyQuaternion(kit.get("c").quaternion);
    expect(dir.dot(curve.getTangentAt(1))).toBeGreaterThan(0.99);
  });

  it("follow can run along a pipe part", () => {
    const { kit, error } = scene("kit3d.pipe({id: 'v', points: [[0, 0, 0], [1, 0.2, 0], [2, 0, 0]], radius: 0.05}); kit3d.box({id: 'c', size: [0.05, 0.05, 0.05]}); kit3d.follow({part: 'c', points: 'v', speed: 1, loop: true})");
    expect(error).toBeNull();
    step(kit, 1);
    expect(at(kit, "c").x).toBeGreaterThan(0.5);
  });

  it("pulse returns to its rest scale, and a beat has two bumps", () => {
    const { kit, error } = scene("kit3d.capsule({id: 'h', radius: 0.05, length: 0.1, at: [0, 0, 0]}); kit3d.get('h').scale.set(2, 2, 2); kit3d.pulse({part: 'h', rate: 60, amount: 0.2})");
    expect(error).toBeNull();
    let max = 0;
    step(kit, 3, () => { max = Math.max(max, kit.get("h").scale.x); });
    expect(max).toBeCloseTo(2.4, 1);
    expect(kit.get("h").scale.x).toBeCloseTo(2, 2); // whole number of beats: back at rest
    const peaks = [...Array(100).keys()].map((i) => pulseShape("beat", i / 100)).filter((v, i, a) => i > 0 && i < 99 && v > a[i - 1] && v >= a[i + 1]);
    expect(peaks.length).toBe(2);
  });

  it("a wave moves vertices and a standing wave keeps its nodes", () => {
    const { kit, error } = scene("kit3d.pipe({id: 's', points: [[-1, 0, 0], [0, 0, 0], [1, 0, 0]], radius: 0.01}); kit3d.waveMotion({part: 's', amplitude: 0.1, wavelength: 1, speed: 1, standing: true})");
    expect(error).toBeNull();
    step(kit, 0.4);
    const geo = (kit.get("s") as THREE.Mesh).geometry;
    const pos = geo.getAttribute("position"), base = geo.userData.waveBase as Float32Array;
    let moved = 0, nodeMoved = 0;
    for (let i = 0; i < pos.count; i++) {
      const d = Math.abs(pos.getY(i) - base[3 * i + 1]);
      moved = Math.max(moved, d);
      if (Math.abs(Math.sin(2 * Math.PI * base[3 * i])) < 1e-3) nodeMoved = Math.max(nodeMoved, d);
    }
    expect(moved).toBeGreaterThan(0.05);
    expect(nodeMoved).toBeLessThan(1e-3);
  });

  it("morph blends vertices, and says what to do when the counts differ", () => {
    const { kit, error } = scene("kit3d.capsule({id: 'a', radius: 0.05, length: 0.1}); kit3d.capsule({id: 'b', radius: 0.05, length: 0.4}); kit3d.morph({part: 'a', to: 'b', duration: 1})");
    expect(error).toBeNull();
    expect(kit.get("b").visible).toBe(false);
    step(kit, 1.5);
    const box = new THREE.Box3().setFromObject(kit.get("a"));
    expect(box.getSize(new THREE.Vector3()).y).toBeCloseTo(0.4, 2);
    expect(scene("kit3d.capsule({id: 'a', radius: 0.05, length: 0.1}); kit3d.box({id: 'b', size: [1, 1, 1]}); kit3d.morph({part: 'a', to: 'b'})").error).toMatch(/same builder/);
  });
});
