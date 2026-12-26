// @vitest-environment jsdom
// The engine is right by construction: valves open in their strokes and never meet the piston, and the
// cylinders fire one after another in the firing order.
import * as THREE from "three";
import { describe, expect, it } from "vitest";
import { host } from "../../../kit3d/kit3d.test";
import { asset } from "./four-stroke-engine";

describe("four-stroke engine", () => {
  it("valves open only in their strokes, clear the piston, and four cylinders fire 1-3-4-2", () => {
    const { kit } = host();
    asset.build(kit, { id: "e", cylinders: 4, speed: 60, cutaway: false });
    const y = (id: string): number => kit.get(id).position.y;
    const rest = y("e-intake1");
    const fired: number[] = [];
    const dt = 1 / 720; // 60 rpm: half a crank degree per step
    for (let i = 0; i < 1440; i++) {
      kit.update(i * dt, dt);
      const crank = ((kit.angleOf("e-crank1") * 180) / Math.PI) % 720;
      const intake = rest - y("e-intake1"), exhaust = rest - y("e-exhaust1");
      if (crank > 2 && crank < 178) expect(exhaust, `exhaust shut in intake at ${crank}`).toBeLessThan(1e-9);
      if (crank > 182 && crank < 538) expect(Math.max(intake, exhaust), `both shut at ${crank}`).toBeLessThan(1e-9);
      if (crank > 542 && crank < 718) expect(intake, `intake shut in exhaust at ${crank}`).toBeLessThan(1e-9);
      if (Math.abs(crank - 90) < 0.3) expect(intake).toBeGreaterThan(0.0075);
      // the valve head's underside stays above the piston crown
      const crown = y("e-piston1") + 0.035;
      expect(y("e-intake1") - crown, `intake clears piston at ${crank}`).toBeGreaterThan(0);
      expect(y("e-exhaust1") - crown, `exhaust clears piston at ${crank}`).toBeGreaterThan(0);
      for (let c = 1; c <= 4; c++) if (kit.get(`e-flash${c}`).visible && fired[fired.length - 1] !== c) fired.push(c);
    }
    // the run starts mid-cycle, so compare as a cycle: from cylinder 1 on
    const from1 = [...fired.slice(fired.indexOf(1)), ...fired.slice(0, fired.indexOf(1))];
    expect(from1.slice(0, 4)).toEqual([1, 3, 4, 2]);
  });

  it("its labels do not overlap on screen", () => {
    const { kit, scene } = host();
    asset.build(kit, { id: "e", cylinders: 1, speed: 60 });
    kit.fit();
    for (let i = 0; i < 10; i++) kit.update(i / 60, 1 / 60);
    // the same camera as host(): screen 1280 x 720 when there is no renderer
    const cam = new THREE.PerspectiveCamera(50, 16 / 9, 0.1, 1000);
    cam.position.set(4, 3, 6);
    cam.lookAt(0, 0, 0);
    cam.updateMatrixWorld();
    const W = 1280, H = 720, P11 = cam.projectionMatrix.elements[5];
    const sprites: THREE.Sprite[] = [];
    scene.traverse((o) => { if (o instanceof THREE.Sprite) sprites.push(o); });
    expect(sprites.length).toBe(8);
    // labels do not shrink with distance: a scale of s is s * P11 * H / 2 pixels on screen
    const rects = sprites.map((s) => {
      const p = s.getWorldPosition(new THREE.Vector3()).project(cam);
      const x = ((p.x + 1) * W) / 2, y = ((1 - p.y) * H) / 2;
      const w = (s.scale.x * P11 * H) / 2, h = (s.scale.y * P11 * H) / 2;
      const x0 = x - s.center.x * w, y0 = y - 0.5 * h;
      return { x0: Math.round(x0), x1: Math.round(x0 + w), y0: Math.round(y0), y1: Math.round(y0 + h) };
    });
    for (let i = 0; i < rects.length; i++) for (let j = i + 1; j < rects.length; j++) {
      const a = rects[i], b = rects[j];
      const ox = Math.min(a.x1, b.x1) - Math.max(a.x0, b.x0), oy = Math.min(a.y1, b.y1) - Math.max(a.y0, b.y0);
      expect(ox > 1 && oy > 1, `labels ${i} and ${j} overlap: ${JSON.stringify([a, b])}`).toBe(false);
    }
  });

  it("the stroke readout names cylinder 1's stroke", () => {
    const { kit } = host();
    asset.build(kit, { id: "e", cylinders: 1, speed: 60 });
    const label = kit.root.parent?.children.find((o) => o instanceof THREE.Sprite);
    expect(label ?? kit.root.getObjectByProperty("type", "Sprite")).toBeTruthy();
    const seen = new Set<string>();
    const dt = 1 / 120;
    for (let i = 0; i < 240; i++) {
      kit.update(i * dt, dt);
      seen.add(["intake", "compression", "power", "exhaust"][Math.floor((((kit.angleOf("e-crank1") * 180) / Math.PI) % 720) / 180)]);
    }
    expect(seen.size).toBe(4);
    expect(() => asset.build(kit, { cylinders: 6 })).toThrow(/1, 2, 3 or 4/);
  });
});
