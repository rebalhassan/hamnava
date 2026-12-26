// @vitest-environment jsdom
import * as THREE from "three";
import { mergeVertices } from "three/addons/utils/BufferGeometryUtils.js";
import { describe, expect, it } from "vitest";
import { runChunk } from "../chunk";
import { strict } from "../nearest";
import { Kit3D, kit3dApi } from "./kit3d";
import { PRESETS } from "./presets";
import { MAT } from "./vendor/lab-kit.js";

export function host(params: Record<string, number> = {}): { kit: Kit3D; scene: THREE.Scene; api: Record<string, unknown> } {
  const scene = new THREE.Scene();
  const camera = new THREE.PerspectiveCamera(50, 16 / 9, 0.1, 1000);
  camera.position.set(4, 3, 6);
  camera.lookAt(0, 0, 0);
  camera.updateMatrixWorld();
  const kit = new Kit3D({ scene, camera, renderer: null, params: () => params });
  return { kit, scene, api: strict(kit3dApi(kit), "kit3d part") };
}

/** Edges used by exactly one triangle: 0 for a closed solid. */
export function openEdges(geo: THREE.BufferGeometry): number {
  const g = mergeVertices(new THREE.BufferGeometry().setAttribute("position", geo.getAttribute("position")).setIndex(geo.getIndex()), 1e-6);
  const idx = g.getIndex();
  if (!idx) return -1;
  const count = new Map<string, number>();
  for (let i = 0; i < idx.count; i += 3) {
    const t = [idx.getX(i), idx.getX(i + 1), idx.getX(i + 2)];
    if (t[0] === t[1] || t[1] === t[2] || t[0] === t[2]) continue; // degenerate
    for (let e = 0; e < 3; e++) {
      const a = t[e], b = t[(e + 1) % 3];
      const key = a < b ? `${a}_${b}` : `${b}_${a}`;
      count.set(key, (count.get(key) ?? 0) + 1);
    }
  }
  return [...count.values()].filter((n) => n === 1).length;
}

const run = (api: Record<string, unknown>, code: string): string | null => runChunk(code, { kit3d: api, THREE });

describe("kit3d parts", () => {
  it("builders return ids and add meshes under the kit root", () => {
    const { kit, api } = host();
    expect(run(api, `
      kit3d.shaft({id: 'axle', radius: 0.01, length: 0.2, axis: 'x'});
      kit3d.gear({id: 'g', teeth: 20, module: 0.003, at: [0, 0.05, 0]});
      kit3d.box({size: [0.1, 0.05, 0.08], material: 'aluminium'});
      kit3d.pipe({points: [[0,0,0],[0.1,0.1,0],[0.2,0.1,0.1]], radius: 0.008, material: 'copper'});
      kit3d.lathe({profile: [[0,0],[0.03,0],[0.03,0.05],[0,0.06]], material: {preset: 'paint', color: '#c0392b'}});
      kit3d.link({length: 0.1});
    `)).toBeNull();
    expect(kit.size).toBe(6);
    expect(kit.get("g")).toBeInstanceOf(THREE.Mesh);
  });

  it("a part sent again under its id replaces it", () => {
    const { kit, api } = host();
    run(api, "kit3d.box({id: 'b', size: [1,1,1]}); kit3d.box({id: 'b', size: [2,1,1]})");
    expect(kit.size).toBe(1);
  });

  it("names a near miss for a wrong material, part, anchor or call", () => {
    const { api } = host();
    expect(run(api, "kit3d.box({size: [1,1,1], material: 'stele'})")).toMatch(/did you mean steel/);
    expect(run(api, "kit3d.box({id: 'casing', size: [1,1,1]}); kit3d.anchor('casng.top')")).toMatch(/no part "casng": did you mean casing/);
    expect(run(api, "kit3d.box({id: 'c', size: [1,1,1]}); kit3d.anchor('c.tpo')")).toMatch(/did you mean top/);
    expect(run(api, "kit3d.gera({})")).toMatch(/did you mean.*\bgear\b/);
    expect(run(api, "kit3d.box({id: 'a.b', size: [1,1,1]})")).toMatch(/may not contain a dot/);
  });

  it("anchors: box anchors follow the part, builder anchors sit where named", () => {
    const { kit, api } = host();
    run(api, "kit3d.box({id: 'b', size: [2, 4, 2], at: [0, 2, 0]}); kit3d.gear({id: 'g', teeth: 30, module: 0.01})");
    kit.root.updateWorldMatrix(true, true);
    expect(kit.anchor("b.top").y).toBeCloseTo(4, 3);
    expect(kit.anchor("b.bottom").y).toBeCloseTo(0, 3);
    expect(kit.anchor("g.pitch").x).toBeCloseTo(0.15, 4);
  });

  it("fit scales the model to about 4 units and centres it", () => {
    const { kit, api } = host();
    run(api, "kit3d.box({size: [0.2, 0.1, 0.1], at: [5, 5, 5]})");
    kit.fit();
    kit.root.updateWorldMatrix(true, true);
    const box = new THREE.Box3().setFromObject(kit.root);
    expect(box.getSize(new THREE.Vector3()).x).toBeCloseTo(4, 2);
    expect(box.getCenter(new THREE.Vector3()).length()).toBeLessThan(1e-6);
  });

  it("a later part does not snap the view; it glides to the new fit", () => {
    const { kit, api } = host();
    run(api, "kit3d.box({size: [1, 1, 1]})");
    kit.fit();
    const before = kit.root.scale.x;
    expect(before).toBeCloseTo(4, 3);
    run(api, "kit3d.box({size: [1, 1, 1], at: [7, 0, 0]})");
    kit.fit();
    expect(kit.root.scale.x).toBeCloseTo(before, 6);
    expect(kit.animating()).toBe(true);
    kit.update(0, 0.1);
    expect(kit.root.scale.x).toBeLessThan(before);
    expect(kit.root.scale.x).toBeGreaterThan(0.5);
    for (let i = 0; i < 5; i++) kit.update(0, 0.1);
    expect(kit.root.scale.x).toBeCloseTo(0.5, 3);
    kit.root.updateWorldMatrix(true, true);
    expect(new THREE.Box3().setFromObject(kit.root).getCenter(new THREE.Vector3()).length()).toBeLessThan(1e-3);
    expect(kit.animating()).toBe(false);
  });

  it("a snapshot taken while the view glides shows the finished fit, then the glide goes on", () => {
    const { kit, api } = host();
    run(api, "kit3d.box({size: [1, 1, 1]})");
    kit.fit();
    run(api, "kit3d.box({size: [1, 1, 1], at: [7, 0, 0]})");
    kit.fit();
    // The snapshot code updates the kit before it renders; that must not undo the finished fit.
    expect(kit.atRest(() => { kit.update(0, 0); return kit.root.scale.x; })).toBeCloseTo(0.5, 3);
    expect(kit.root.scale.x).toBeCloseTo(4, 3);
    expect(kit.animating()).toBe(true);
    // A glide is not the model moving on its own.
    expect(kit.moves()).toBe(false);
  });

  it("with fit off, a later part moves nothing", () => {
    const { kit, api } = host();
    run(api, "kit3d.fit(false); kit3d.box({size: [1, 1, 1]})");
    kit.fit();
    run(api, "kit3d.box({size: [1, 1, 1], at: [7, 0, 0]})");
    kit.fit();
    kit.update(0, 1);
    expect(kit.root.scale.x).toBe(1);
  });

  it("a failed part that is rolled back leaves the view where it was", () => {
    const { kit, api } = host();
    run(api, "kit3d.box({size: [1, 1, 1]})");
    kit.fit();
    const snap = kit.snapshot();
    run(api, "kit3d.box({size: [1, 1, 1], at: [7, 0, 0]}); throw new Error('boom')");
    kit.fit();
    kit.rollback(snap.ids, snap.labels, snap.motions);
    kit.fit();
    for (let i = 0; i < 6; i++) kit.update(0, 0.1);
    expect(kit.root.scale.x).toBeCloseTo(4, 3);
  });

  it("rollback removes what a failed element added", () => {
    const { kit, api } = host();
    run(api, "kit3d.box({id: 'keep', size: [1,1,1]})");
    const snap = kit.snapshot();
    expect(run(api, "kit3d.box({id: 'drop', size: [1,1,1]}); kit3d.label('x', 'drop.top'); throw new Error('boom')")).toBe("boom");
    kit.rollback(snap.ids, snap.labels, snap.motions);
    expect(kit.size).toBe(1);
    expect(() => kit.get("drop")).toThrow();
  });

  it("labels need a real target", () => {
    const { api } = host();
    expect(run(api, "kit3d.box({id: 'b', size: [1,1,1]}); kit3d.label('Housing', 'b.top')")).toBeNull();
    expect(run(api, "kit3d.label('Nope', 'b.cetner')")).toMatch(/did you mean/);
  });

  it("a label with the same text as one shown replaces it, so a scene's labels and the model's don't double up", () => {
    const { api, scene } = host();
    const sprites = () => scene.children.filter((c) => c instanceof THREE.Sprite).length;
    expect(run(api, "kit3d.box({id: 'b', size: [1,1,1]}); kit3d.label('Piston', 'b.left', {id: 'scene-piston'}); kit3d.label('Rod', 'b.top')")).toBeNull();
    expect(sprites()).toBe(2);
    expect(run(api, "kit3d.label('piston ', 'b.center')")).toBeNull(); // the model labels it again, another anchor
    expect(sprites()).toBe(2);
  });

  it("machine-skill builders make closed solids", () => {
    const { kit, api } = host();
    run(api, `
      kit3d.shaft({id: 'shaft', radius: 0.01, length: 0.2});
      kit3d.tube({id: 'tube', outer: 0.03, inner: 0.02, length: 0.1});
      kit3d.gear({id: 'gear', teeth: 18, module: 0.003, bore: 0.005});
      kit3d.lathe({id: 'lathe', profile: [[0,0],[0.03,0],[0.03,0.05],[0,0.06]]});
      kit3d.box({id: 'box', size: [0.1, 0.05, 0.08]});
      kit3d.link({id: 'link', length: 0.1});
    `);
    for (const id of ["shaft", "tube", "gear", "lathe", "box", "link"]) {
      expect(openEdges((kit.get(id) as THREE.Mesh).geometry), id).toBe(0);
    }
  });
});

describe("kit3d mechanisms", () => {
  const step = (kit: Kit3D, seconds: number, dt = 1 / 120): void => {
    for (let i = 0; i < Math.round(seconds / dt); i++) kit.update(i * dt, dt);
  };

  it("a gear pair turns the driven gear the other way at the tooth ratio", () => {
    const { kit, api } = host();
    run(api, `
      kit3d.gear({id: 'a', teeth: 20, module: 0.01});
      kit3d.gear({id: 'b', teeth: 40, module: 0.01, at: [0.3, 0, 0]});
      kit3d.spin({part: 'a', rpm: 60});
      kit3d.gearPair({driver: 'a', driven: 'b'});
    `);
    step(kit, 0.25);
    const angle = (id: string): number => new THREE.Euler().setFromQuaternion(kit.get(id).quaternion, "YXZ").y;
    expect(angle("a")).toBeCloseTo(Math.PI / 2, 1);
    expect(angle("b")).toBeCloseTo(-Math.PI / 4 + Math.PI / 40, 1);
  });

  it("a crank-slider moves the piston through twice the crank radius", () => {
    const { kit, api } = host();
    run(api, `
      kit3d.group({id: 'engine'});
      kit3d.disc({id: 'crank', parent: 'engine', radius: 0.05, thickness: 0.02, axis: 'z'});
      kit3d.box({id: 'rod', parent: 'engine', size: [0.02, 0.15, 0.01]});
      kit3d.lathe({id: 'piston', parent: 'engine', profile: [[0,-0.02],[0.04,-0.02],[0.04,0.03],[0,0.03]]});
      kit3d.crankSlider({crank: 'crank', rod: 'rod', piston: 'piston', radius: 0.04, length: 0.15, rpm: 60});
    `);
    let lo = Infinity, hi = -Infinity;
    for (let i = 0; i < 240; i++) {
      kit.update(i / 240, 1 / 240);
      const y = kit.get("piston").position.y;
      lo = Math.min(lo, y);
      hi = Math.max(hi, y);
    }
    expect(hi - lo).toBeCloseTo(0.08, 3);
    expect(hi).toBeCloseTo(0.19, 3);
  });

  it("explode moves top-level parts out and back", () => {
    const { kit, api } = host();
    run(api, "kit3d.box({id: 'l', size: [1,1,1], at: [-1, 0, 0]}); kit3d.box({id: 'r', size: [1,1,1], at: [1, 0, 0]}); kit3d.explode(1)");
    step(kit, 3);
    expect(kit.get("r").position.x).toBeGreaterThan(1.2);
    run(api, "kit3d.explode(0)");
    step(kit, 3);
    expect(kit.get("r").position.x).toBeCloseTo(1, 3);
  });

  it("modes and speeds can follow a param slider by name", () => {
    const params = { speed: 30 };
    const { kit, api } = host(params);
    expect(run(api, "kit3d.shaft({id: 's', radius: 0.01, length: 0.1}); kit3d.spin({part: 's', rpm: 'speed'})")).toBeNull();
    expect(run(api, "kit3d.explode('sped')")).toMatch(/did you mean speed/);
    step(kit, 0.5);
    expect(kit.animating()).toBe(true);
  });
});

describe("kit3d material presets", () => {
  it("extra presets do not shadow machine-skill's, and every preset builds a material by name and with a colour", () => {
    for (const name of Object.keys(PRESETS)) expect(MAT, `preset ${name} shadows MAT`).not.toHaveProperty(name);
    const { kit } = host();
    for (const name of [...Object.keys(MAT), ...Object.keys(PRESETS)]) {
      expect(kit.material(name), name).toBeInstanceOf(THREE.Material);
      expect(kit.material({ preset: name, color: "#3366aa" }), name).toBeInstanceOf(THREE.Material);
    }
    expect(() => kit.material("steal")).toThrow(/did you mean steel/);
  });
});

describe("kit3d crank pin", () => {
  it("the rod's big end stays on a pin fixed to the turning crank", () => {
    const { kit, api } = host();
    run(api, "kit3d.group({id: 'e'}); kit3d.disc({id: 'crank', parent: 'e', radius: 0.05, thickness: 0.01, axis: 'z'}); kit3d.shaft({id: 'pin', parent: 'crank', radius: 0.005, length: 0.02, axis: 'z', at: [0, 0.04, 0]}); kit3d.box({id: 'rod', parent: 'e', size: [0.01, 0.14, 0.01]}); kit3d.box({id: 'piston', parent: 'e', size: [0.06, 0.04, 0.06]}); kit3d.crankSlider({crank: 'crank', rod: 'rod', piston: 'piston', radius: 0.04, length: 0.14, rpm: 60})");
    const dt = 1 / 120;
    for (let i = 0; i < 50; i++) {
      kit.update(i * dt, dt);
      kit.root.updateMatrixWorld(true);
      const pin = kit.get("pin").getWorldPosition(new THREE.Vector3());
      const rod = kit.get("rod").getWorldPosition(new THREE.Vector3()), wrist = kit.get("piston").getWorldPosition(new THREE.Vector3());
      const bigEnd = rod.clone().multiplyScalar(2).sub(wrist);
      expect(pin.distanceTo(bigEnd), `step ${i}`).toBeLessThan(1e-6);
    }
  });
});

describe("kit3d cam timing", () => {
  it("a cam with an open window lifts only inside it, shifted by phase, and angleOf reads the turn", () => {
    const { kit, api } = host();
    run(api, "kit3d.disc({id: 'c', radius: 0.02, thickness: 0.01, axis: 'z'}); kit3d.shaft({id: 'v', radius: 0.003, length: 0.05}); kit3d.spin({part: 'c', rpm: 60}); kit3d.cam({cam: 'c', follower: 'v', lift: 0.01, open: [0, 90], phase: -90})");
    const y = (): number => kit.get("v").position.y;
    const lifts: number[] = [];
    const dt = 1 / 360; // 60 rpm: 1 degree per step
    for (let i = 0; i < 360; i++) { kit.update(i * dt, dt); lifts.push(y()); }
    // phase -90: the window [0, 90] of the turn comes at cam angles 90..180
    expect(Math.max(...lifts.slice(0, 85))).toBeLessThan(1e-9);
    expect(Math.max(...lifts.slice(130, 140))).toBeGreaterThan(0.0095);
    expect(Math.max(...lifts.slice(185, 360))).toBeLessThan(1e-9);
    expect(kit.angleOf("c")).toBeCloseTo(2 * Math.PI, 1);
    expect(run(api, "kit3d.cam({cam: 'c', follower: 'v', lift: 0.01, open: [90, 10]})")).toMatch(/open/);
  });
});

describe("kit3d effects", () => {
  const step = (kit: Kit3D, seconds: number, dt = 1 / 60): void => {
    for (let i = 0; i < Math.round(seconds / dt); i++) kit.update(i * dt, dt);
  };

  it("sparks emit at their rate and fall back to the ground", () => {
    const { kit, api } = host({ rate: 0 });
    expect(run(api, "kit3d.sparks({id: 'sp', at: [0, 1, 0], rate: 200, speed: 2})")).toBeNull();
    step(kit, 0.5);
    const k = (kit.get("sp") as THREE.Points).geometry.getAttribute("aK");
    const live = Array.from({ length: k.count }, (_, i) => k.getX(i)).filter((v) => v > 0).length;
    expect(live).toBeGreaterThan(50);
    const y = (kit.get("sp") as THREE.Points).geometry.getAttribute("position");
    for (let i = 0; i < y.count; i++) expect(y.getY(i)).toBeGreaterThanOrEqual(0);
    expect(run(api, "kit3d.sparks({id: 'sp', at: [0, 1, 0], rate: 'rat'})")).toMatch(/did you mean rate/);
  });

  it("a plume follows its power, which may be a slider, and does not change the model's fit", () => {
    const params = { throttle: 0.5 };
    const { kit, api } = host(params);
    run(api, "kit3d.box({id: 'b', size: [1, 1, 1]})");
    kit.fit();
    const scale = kit.root.scale.x;
    expect(run(api, "kit3d.plume({id: 'p', at: [0, -0.5, 0], radius: 0.2, length: 3, power: 'throttle'})")).toBeNull();
    kit.fit();
    expect(kit.root.scale.x).toBeCloseTo(scale, 6);
    step(kit, 0.1);
    const mat = (kit.get("p").children[0] as THREE.Mesh).material as THREE.ShaderMaterial;
    expect(mat.uniforms.uP.value).toBeCloseTo(0.5, 6);
    params.throttle = 1;
    step(kit, 0.1);
    expect(mat.uniforms.uP.value).toBeCloseTo(1, 6);
    expect(run(api, "kit3d.plume({radius: 0})")).toMatch(/radius/);
  });
});
