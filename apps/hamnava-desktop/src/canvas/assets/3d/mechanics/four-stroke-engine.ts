// A whole four-stroke engine: pistons, rods and crank throws in firing order, an overhead camshaft at half
// crank speed (a 2:1 timing drive) whose lobes are shaped from the same valve timing that moves the valves,
// a spark flash at the start of each power stroke, and a readout of cylinder 1's stroke.
// Sizes are a small car engine's: 80 mm bore, 80 mm stroke, 140 mm rods, 100 mm between cylinders.
import type { Kit3D, Vec3 } from "../../../kit3d/kit3d";
import type { Asset3d } from "../../asset3d";

const BORE = 0.0405, R = 0.04, ROD = 0.14, PITCH = 0.1, LIFT = 0.008;
const CAM_Y = 0.31, BASE = 0.012, VALVE_Z = -0.012;
const STROKES = ["intake", "compression", "power", "exhaust"];
/** Crank degrees after cylinder 1 at which each cylinder fires (1-3-4-2 for four, even spacing otherwise). */
const OFFSETS: Record<number, number[]> = { 1: [0], 2: [0, 360], 3: [0, 480, 240], 4: [0, 540, 180, 360] };

/** Cam lobe outline in the y-z plane (as extrude's x, y after a 90 degree turn about y), from the valve timing. */
function lobe(open: [number, number], phase: number): [number, number][] {
  const pts: [number, number][] = [];
  for (let i = 0; i < 120; i++) {
    const phi = (i / 120) * 2 * Math.PI; // body angle from +y toward +z
    const a = Math.PI - phi; // cam turn at which this point of the lobe touches the valve below
    const u = ((((a / (2 * Math.PI)) + phase / 360) % 1) + 1) % 1;
    const x = (((u - open[0] / 360) % 1) + 1) % 1, span = (open[1] - open[0]) / 360;
    const r = BASE + (x < span ? LIFT * (1 - Math.cos((x / span) * 2 * Math.PI)) / 2 : 0);
    pts.push([-r * Math.sin(phi), r * Math.cos(phi)]);
  }
  return pts;
}

function build(kit: Kit3D, o: { id?: string; cylinders?: number; speed?: number | string; cutaway?: boolean } = {}): string[] {
  const n = o.cylinders ?? 1;
  if (!Number.isInteger(n) || n < 1 || n > 4) throw new Error("fourStrokeEngine cylinders must be 1, 2, 3 or 4");
  const id = o.id ?? "engine", speed = o.speed ?? 30;
  const p = (s: string): string => `${id}-${s}`;
  const L = n * PITCH, xs = Array.from({ length: n }, (_, i) => (i - (n - 1) / 2) * PITCH);
  kit.group({ id });
  // block with the bores (the extrude bevel narrows holes, so cut them a bevel wider than the bore)
  const circle = (cx: number, r: number): [number, number][] => Array.from({ length: 64 }, (_, k) => [cx + r * Math.cos((k / 64) * 2 * Math.PI), r * Math.sin((k / 64) * 2 * Math.PI)]);
  kit.extrude({ id: p("block"), parent: id, outline: [[-L / 2, -0.05], [L / 2, -0.05], [L / 2, 0.05], [-L / 2, 0.05]], holes: xs.map((x) => circle(x, BORE + 0.0067).reverse()), depth: 0.11, rotate: [-90, 0, 0], at: [0, 0.175, 0], material: "castIron", xray: true });
  kit.box({ id: p("head"), parent: id, size: [L, 0.015, 0.1], at: [0, 0.2375, 0], material: "aluminium", xray: true });
  kit.shaft({ id: p("camshaft"), parent: id, radius: 0.008, length: L + 0.04, axis: "x", at: [0, CAM_Y, VALVE_Z], material: "steelDark" });
  xs.forEach((x, i) => {
    const off = OFFSETS[n][i], phi = (off % 360) * Math.PI / 180, c = (k: string): string => p(`${k}${i + 1}`);
    // crank throw: an invisible turning centre with two webs and the pin, the pin a quarter turn ahead by phase
    kit.group({ id: c("crank"), parent: id, at: [x, 0, 0] });
    kit.spin({ part: c("crank"), rpm: speed, axis: "x" });
    const pin: Vec3 = [0, R * Math.cos(phi), R * Math.sin(phi)];
    for (const side of [-1, 1]) kit.disc({ id: c(side < 0 ? "web-a" : "web-b"), parent: c("crank"), radius: 0.045, thickness: 0.01, axis: "x", at: [side * 0.016, 0, 0], material: "steel" });
    kit.shaft({ id: c("pin"), parent: c("crank"), radius: 0.012, length: 0.022, axis: "x", at: pin, material: "stainless" });
    kit.box({ id: c("rod"), parent: id, size: [0.012, ROD, 0.022], material: "steelDark" });
    kit.lathe({ id: c("piston"), parent: id, profile: [[0, -0.022], [BORE - 0.001, -0.022], [BORE - 0.001, 0.033], [BORE - 0.003, 0.035], [0, 0.035]], material: "aluminiumMachined" });
    kit.crankSlider({ crank: c("crank"), rod: c("rod"), piston: c("piston"), radius: R, length: ROD, phase: -off });
    // valves (intake toward -x, exhaust toward +x), pushed down by their lobes; timing in cam degrees
    for (const [name, dx, open] of [["intake", -0.018, [0, 90]], ["exhaust", 0.018, [270, 360]]] as const) {
      kit.lathe({ id: c(name), parent: id, profile: [[0, 0], [0.014, 0], [0.014, 0.003], [0.004, 0.008], [0.0035, 0.008], [0.0035, 0.074], [0, 0.074]], at: [x + dx, 0.224, VALVE_Z], material: name === "intake" ? "stainless" : "inconel" });
      kit.extrude({ id: c(`${name}-lobe`), parent: p("camshaft"), outline: lobe([open[0], open[1]], -off / 2), depth: 0.01, rotate: [0, 90, 0], at: [x + dx, 0, 0], material: "steel" });
      kit.cam({ cam: p("camshaft"), follower: c(name), lift: -LIFT, open: [open[0], open[1]], phase: -off / 2 });
    }
    kit.lathe({ id: c("plug"), parent: id, profile: [[0, 0.232], [0.004, 0.232], [0.006, 0.25], [0.008, 0.25], [0.008, 0.29], [0, 0.29]], at: [x, 0, VALVE_Z], material: "ceramic" });
    // the spark: a flash in the chamber for the first 60 crank degrees of the power stroke
    kit.lathe({ id: c("flash"), parent: id, profile: [[0, 0.216], [0.03, 0.218], [0.02, 0.228], [0, 0.229]], material: { preset: "glow", color: "#ffb347" } });
    kit.drive(c("flash"), () => {
      const cyc = ((((kit.angleOf(c("crank")) * 180) / Math.PI - off) % 720) + 720) % 720;
      const k = cyc >= 360 && cyc < 420 ? 1 - (cyc - 360) / 60 : 0;
      const flash = kit.get(c("flash"));
      flash.visible = k > 0.02;
      flash.scale.setScalar(0.4 + 0.6 * k);
    }, "flash");
  });
  // the main journal turns with cylinder 1's throw; the camshaft follows at half speed
  kit.shaft({ id: p("journal"), parent: p("crank1"), radius: 0.014, length: L + 0.04, axis: "x", at: [-xs[0], 0, 0], material: "steel" });
  kit.beltDrive({ driver: p("crank1"), driven: p("camshaft"), radii: [1, 2] });
  const stroke = (): string => STROKES[Math.floor((((((kit.angleOf(p("crank1")) * 180) / Math.PI) % 720) + 720) % 720) / 180)];
  kit.label("Cylinder 1:", `${p("head")}.top`, { id: p("stroke-label"), value: stroke });
  kit.label("Piston", `${p("piston1")}.left`, { id: p("piston-label") });
  kit.label("Connecting rod", `${p("rod1")}.center`, { id: p("rod-label") });
  kit.label("Crankshaft", `${p("journal")}.start`, { id: p("crank-label") });
  kit.label("Camshaft", `${p("camshaft")}.end`, { id: p("cam-label") });
  kit.label("Intake valve", `${p("intake1")}.center`, { id: p("intake-label") });
  kit.label("Exhaust valve", `${p("exhaust1")}.center`, { id: p("exhaust-label") });
  kit.label("Spark plug", `${p("plug1")}.top`, { id: p("plug-label") });
  if (o.cutaway ?? true) kit.cutaway({ a: [0, 0, 1] });
  return [id];
}

export const asset: Asset3d = {
  card: {
    id: "four-stroke-engine", mode: "3d", kind: "scene", domain: "mechanics", call: "kit3d.fourStrokeEngine",
    summary: "A whole cut-open four-stroke piston engine running: pistons, rods, crankshaft, camshaft, valves, spark, stroke readout.",
    aliases: ["car engine", "internal combustion engine", "petrol engine", "otto cycle", "four stroke", "piston engine"],
    answers: ["how does a car engine work", "what are the four strokes of an engine", "show me an engine running"],
    anchors: [],
    params: [{ name: "cylinders", note: "1 to 4, inline, firing 1-3-4-2", range: [1, 4], default: "1" }, { name: "speed", note: "crank rpm or a slider name; show it slow", default: "30" }, { name: "cutaway", note: "front half removed", default: "true" }, { name: "id", note: "prefix of part ids: <id>-piston1, -rod1, -journal, -camshaft, -intake1, -exhaust1, -plug1" }],
    facts: "Intake, compression, power, exhaust: two crank turns per cycle, so the camshaft turns at half crank speed. The spark fires at the top of compression. Already labelled and framed: narrate over it.",
    example: "kit3d.fourStrokeEngine({id: 'engine', cylinders: 1, speed: 30})",
  },
  build,
  gallery: ["kit3d.fourStrokeEngine({cylinders: 4, speed: 30})", "kit3d.fourStrokeEngine({cylinders: 2, cutaway: false})"],
};
