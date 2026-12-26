// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from "vitest";

interface Runtime {
  __prepare(stage: { mode: "3d"; title: string }): { error: string | null };
  __canvas(element: { mode: "3d"; fresh: boolean; title: string; code: string }): { error: string | null; notes: string[] };
}
const page = window as unknown as Runtime;
// jsdom has no WebGL: a renderer that only counts how many were made.
const made = vi.hoisted(() => ({ renderers: 0 }));
let frame: FrameRequestCallback;

vi.mock("three", async (original) => ({
  ...(await original<typeof import("three")>()),
  WebGLRenderer: class {
    shadowMap = { enabled: false };
    constructor() { made.renderers += 1; }
    setPixelRatio(): void {}
    setSize(): void {}
    render(): void {}
    dispose(): void {}
    forceContextLoss(): void {}
  },
}));

beforeEach(async () => {
  vi.resetModules();
  made.renderers = 0;
  document.body.innerHTML = '<div id="stage"></div><div id="params"></div>';
  vi.spyOn(window, "requestAnimationFrame").mockImplementation((fn) => { frame = fn; return 1; });
  await import("./runtime");
});

const part = (code: string, fresh = true): string | null => page.__canvas({ mode: "3d", fresh, title: "Engine", code }).error;
const lit = "if (!scene.children.some((c) => c.castShadow)) throw Error('unlit');";
const floor = "const floor = scene.getObjectByName('stage-floor');";
const open = () => page.__prepare({ mode: "3d", title: "Engine" });
const play = (seconds: number): void => {
  const start = performance.now();
  for (let t = 0; t <= seconds; t += 0.05) frame(start + t * 1000);
};

describe("a 3D stage prepared before the first part", () => {
  it("is lit already, and the first part joins it instead of starting a new one", () => {
    expect(open().error).toBeNull();
    expect(part(`${lit} kit3d.box({id: 'base', size: [1, 1, 1]});`)).toBeNull();
    expect(made.renderers).toBe(1);
    expect(part("kit3d.box({id: 'lid', size: [1, 1, 1], at: [0, 1, 0]}); kit3d.label('Base', 'base.top');", false)).toBeNull();
  });

  it("keeps its floor, which settles just under the model", () => {
    open();
    expect(part(`${floor} if (!floor) throw Error('no floor'); state.floor = floor; kit3d.box({id: 'base', size: [1, 1, 1]});`)).toBeNull();
    play(2);
    // A 1 m cube is fitted to 4 units, so its underside is at -2.
    expect(part(`${floor} if (floor !== state.floor) throw Error('swapped'); if (!(floor.position.y < -2 && floor.position.y > -2.5)) throw Error('at ' + floor.position.y);`, false)).toBeNull();
  });

  it("has the same floor when no stage was opened first", () => {
    expect(part("kit3d.box({id: 'base', size: [1, 1, 1]});")).toBeNull();
    expect(part(`${floor} if (!floor?.visible) throw Error('no floor');`, false)).toBeNull();
  });

  it("hides the floor from code that places the model itself", () => {
    expect(part("kit3d.fit(false); kit3d.box({id: 'base', size: [1, 1, 1]});")).toBeNull();
    expect(part(`${floor} if (floor.visible) throw Error('floor in the way');`, false)).toBeNull();
  });

  it("starts clean after a first part that failed half way", () => {
    open();
    expect(part("kit3d.box({id: 'base', size: [1, 1, 1]}); scene.userData.half = true; throw Error('bad');")).toBe("bad");
    expect(part("if (scene.userData.half) throw Error('not clean'); kit3d.box({id: 'base', size: [1, 1, 1]});")).toBeNull();
  });

  it("gives a raw three.js scene the plain lights it had before", () => {
    open();
    expect(part("scene.add(new THREE.Mesh(new THREE.BoxGeometry(), new THREE.MeshStandardMaterial())); state.shadows = scene.children.some((c) => c.castShadow);")).toBeNull();
    expect(part("if (state.shadows) throw Error('studio lights');", false)).toBeNull();
  });
});
