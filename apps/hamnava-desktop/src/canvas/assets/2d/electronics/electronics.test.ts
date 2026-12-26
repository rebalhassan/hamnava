import { describe, expect, it } from "vitest";
import { runChunk } from "../../../chunk";
import { type Pt, type Rect, Kit, SLOTS, crosses, overlap } from "../../../kit";
import { assetKitApi } from "../../api";
import { marks } from "./circuit";
import { type Geo, layoutCircuit } from "./layout";
import { type Netlist, conducting, formatValue, parseNetlist } from "./netlist";

const measure = (text: string, font: string): number => text.length * Number(/(\d+(?:\.\d+)?)px/.exec(font)?.[1] ?? 16) * 0.55;

function lay(o: unknown, slot = "full"): { n: Netlist; geo: Geo; r: Rect } {
  const kit = new Kit(measure);
  const n = parseNetlist(o);
  const r = SLOTS[slot];
  return { n, r, geo: layoutCircuit(n, r, (s, x, cy, t) => kit.text(kit.measure, s, x, cy, t), conducting(n)) };
}
// One name for every point within a hundredth of a pixel of another: the same point reached two ways.
const seen: Pt[] = [];
function key(p: Pt): string {
  let q = seen.find((s) => Math.abs(s[0] - p[0]) < 0.01 && Math.abs(s[1] - p[1]) < 0.01);
  if (!q) { q = [p[0], p[1]]; seen.push(q); if (seen.length > 100000) seen.length = 0; }
  return `${q[0].toFixed(3)},${q[1].toFixed(3)}`;
}
const same = (a: Pt, b: Pt): boolean => Math.abs(a[0] - b[0]) < 0.05 && Math.abs(a[1] - b[1]) < 0.05;

/** Every problem with a laid-out schematic, in words; [] when it is clean. */
function problems(geo: Geo, r: Rect): string[] {
  const out: string[] = [];
  const { wires, bodies, texts } = geo;
  for (const [a, b] of wires) if (a[0] !== b[0] && a[1] !== b[1] && !(Math.abs(a[0] - b[0]) < 1e-6 || Math.abs(a[1] - b[1]) < 1e-6)) out.push(`slanted wire ${key(a)}-${key(b)}`);
  // Wires meet only end to end: no crossings, no T without a split, no wire lying on another.
  for (let i = 0; i < wires.length; i++) {
    for (let j = i + 1; j < wires.length; j++) {
      const [p, q] = [wires[i], wires[j]];
      const lo = (s: [Pt, Pt], d: 0 | 1): number => Math.min(s[0][d], s[1][d]);
      const hi = (s: [Pt, Pt], d: 0 | 1): number => Math.max(s[0][d], s[1][d]);
      const x0 = Math.max(lo(p, 0), lo(q, 0)); const x1 = Math.min(hi(p, 0), hi(q, 0));
      const y0 = Math.max(lo(p, 1), lo(q, 1)); const y1 = Math.min(hi(p, 1), hi(q, 1));
      if (x0 > x1 + 0.05 || y0 > y1 + 0.05) continue;
      if (x1 - x0 > 0.1 || y1 - y0 > 0.1) { out.push(`wires overlap at ${key([x0, y0])}`); continue; }
      const pt: Pt = [x0, y0];
      if (!(p.some((e) => same(e, pt)) && q.some((e) => same(e, pt)))) out.push(`wires cross at ${key(pt)}`);
    }
  }
  // A junction dot exactly where three or more wire ends or terminals meet.
  const ends = new Map<string, number>();
  for (const w of wires) for (const e of w) ends.set(key(e), (ends.get(key(e)) ?? 0) + 1);
  for (const b of bodies) for (const e of b.terminals) ends.set(key(e), (ends.get(key(e)) ?? 0) + 1);
  // the ground symbol hangs on the end of its lead
  const g = geo.ground;
  if (g) for (const w of wires) for (const e of w) if (e[0] === g[0] && e[1] > g[1]) ends.set(key(e), (ends.get(key(e)) ?? 0) + 1);
  const dots = new Set(geo.dots.map(key));
  for (const [k, n] of ends) {
    if (n >= 3 && !dots.has(k)) out.push(`no dot at the junction ${k}`);
    if (n === 1) out.push(`loose end at ${k}`);
  }
  for (const d of dots) if ((ends.get(d) ?? 0) < 3) out.push(`dot at ${d} is not a junction`);
  // Symbols, values and wires keep apart.
  for (let i = 0; i < bodies.length; i++) for (let j = i + 1; j < bodies.length; j++) if (overlap(bodies[i].rect, bodies[j].rect, 0)) out.push(`${bodies[i].id} overlaps ${bodies[j].id}`);
  const letters = texts.filter((t) => bodies.some((b) => b.shape.letter === t.text && overlap(b.rect, t.rect, 0)));
  const values = texts.filter((t) => !letters.includes(t));
  for (let i = 0; i < values.length; i++) {
    for (let j = i + 1; j < values.length; j++) if (overlap(values[i].rect, values[j].rect, 0)) out.push(`"${values[i].text}" overlaps "${values[j].text}"`);
    for (const b of bodies) if (overlap(values[i].rect, b.rect, 0)) out.push(`"${values[i].text}" covers ${b.id}`);
    for (const w of wires) if (crosses(w, values[i].rect, 0)) out.push(`a wire runs through "${values[i].text}"`);
  }
  for (const b of bodies) for (const w of wires) if (crosses(w, b.rect, 2)) out.push(`a wire runs through ${b.id}`);
  const B = geo.bounds;
  if (B.x < r.x - 0.5 || B.y < r.y - 0.5 || B.x + B.w > r.x + r.w + 0.5 || B.y + B.h > r.y + r.h + 0.5) out.push("runs out of its slot");
  return out;
}

/** The nodes joined by wires alone, and with the loop's parts too. */
function graph(geo: Geo, withParts: boolean): (p: Pt) => string {
  const parent = new Map<string, string>();
  const find = (k: string): string => { const p = parent.get(k) ?? k; if (p === k) return k; const r = find(p); parent.set(k, r); return r; };
  const join = (a: Pt, b: Pt): void => { parent.set(find(key(a)), find(key(b))); };
  for (const [a, b] of geo.wires) join(a, b);
  if (withParts) for (const b of geo.bodies) if (!b.meter) join(b.terminals[0], b.terminals[1]);
  return (p) => find(key(p));
}

const CASES: Record<string, unknown> = {
  led: { parts: ["battery", { type: "resistor", value: "330 Ω" }, "led"] },
  series: { parts: ["cell", "lamp", "lamp", "lamp"] },
  parallel: { parts: ["battery", { parallel: [["lamp"], ["lamp"], ["lamp"]] }] },
  meters: { parts: [{ type: "battery", volts: 6 }, "switch", "ammeter", { type: "lamp", id: "bulb" }, "resistor", { type: "voltmeter", across: "bulb", value: "4 V" }] },
  nested: { parts: ["dc", { parallel: [["lamp", "switch"], ["resistor", "led"]] }, { type: "voltmeter", across: "lamp1" }, { type: "voltmeter", across: "p1" }, { type: "voltmeter", across: "supply" }] },
  largest: { parts: [{ type: "dc", value: "12 V" }, { type: "fuse", value: "3 A" }, { type: "switch", closed: true }, { parallel: [[{ type: "lamp", value: "6 W" }], ["resistor", "led"], ["motor", "button"]] }, "ammeter", { parallel: [["variable-resistor"], [{ type: "capacitor", value: "100 µF" }]] }, "buzzer", "diode", "ground", { type: "voltmeter", across: "p1" }, { type: "voltmeter", across: "supply" }] },
};

describe("circuit netlists", () => {
  it("reads parts as names or objects, with ids, values and the loop turned to start at the source", () => {
    const n = parseNetlist({ parts: ["Light bulb", { type: "battery", volts: 9 }, { type: "resistor", ohms: 4700 }, "closed switch"] });
    expect(n.source).toMatchObject({ id: "battery", type: "battery", text: "9 V" });
    expect(n.loop.map((e) => ("part" in e ? e.part.id : e.group.id))).toEqual(["r1", "sw1", "lamp1"]);
    expect(n.loop[0]).toMatchObject({ part: { text: "4.7 kΩ" } });
    expect(n.loop[1]).toMatchObject({ part: { closed: true } });
    expect(parseNetlist(["cell", "lamp"]).loop).toHaveLength(1);
    expect(formatValue("resistor", 1_000_000)).toBe("1 MΩ");
  });

  it("clamps a battery's cells and reads the flow and style words", () => {
    const n = parseNetlist({ parts: [{ type: "battery", cells: 40 }, "lamp"], flow: "electrons", style: "zigzag" });
    expect(n.source.cells).toBe(4);
    expect(n.flow).toBe("electron");
    expect(n.style).toBe("us");
    expect(parseNetlist({ parts: [{ type: "battery", cells: 0 }, "lamp"], flow: true }).source.cells).toBe(2);
  });

  it("answers bad netlists with errors that say what to write", () => {
    const bad = (o: unknown): string => { try { parseNetlist(o); } catch (e) { expect(e).toBeInstanceOf(Error); return (e as Error).message; } return ""; };
    expect(bad({ parts: ["battery", "resisor"] })).toMatch(/unknown part "resisor": did you mean resistor/);
    expect(bad({ parts: [] })).toMatch(/empty/);
    expect(bad(undefined)).toMatch(/parts:/);
    expect(bad({ parts: ["battery", "lamp", { type: "voltmeter", across: "r1" }] })).toMatch(/no such part.*lamp1/);
    expect(bad({ parts: ["battery", "lamp", { type: "voltmeter", across: "lamb1" }] })).toMatch(/did you mean lamp1/);
    expect(bad({ parts: ["lamp", "resistor"] })).toMatch(/needs a source/);
    expect(bad({ parts: ["battery", "cell", "lamp"] })).toMatch(/one source/);
    expect(bad({ parts: ["battery", "voltmeter", "lamp"] })).toMatch(/across a part, not in the loop/);
    expect(bad({ parts: ["battery", { parallel: [["lamp"], ["ammeter"]] }] })).toMatch(/shorts/);
    expect(bad({ parts: ["battery", "ground", "lamp"] })).toMatch(/negative terminal/);
    expect(bad({ parts: ["battery", { parallel: [["lamp"]] }] })).toMatch(/2 to 4 branches/);
    expect(bad({ parts: ["battery", { type: "lamp", id: "x" }, { type: "lamp", id: "x" }] })).toMatch(/both called "x"/);
    expect(bad({ parts: ["battery", ...Array(9).fill("lamp")] })).toMatch(/at most 8/);
    expect(bad({ parts: ["battery", { parallel: [["lamp"], ["lamp", "lamp"]] }, { type: "voltmeter", across: "lamp2" }] })).toMatch(/across the group|first branch|p1/);
    expect(bad({ parts: ["battery", "lamp", { type: "voltmeter", across: "lamp1" }, { type: "voltmeter", across: "lamp1" }] })).toMatch(/two voltmeters/);
  });

  it("works out where current flows", () => {
    expect(conducting(parseNetlist(["battery", "switch", "lamp"])).size).toBe(0);
    expect(conducting(parseNetlist(["battery", { type: "switch", closed: true }, "lamp"])).has("lamp1")).toBe(true);
    expect(conducting(parseNetlist(["battery", { type: "led", reverse: true }, "lamp"])).size).toBe(0);
    expect(conducting(parseNetlist(["battery", "capacitor", "lamp"])).size).toBe(0);
    expect(conducting(parseNetlist(["ac", "capacitor", "lamp"])).has("lamp1")).toBe(true);
    // One open branch leaves the other lit, like a string of lights wired in parallel.
    const on = conducting(parseNetlist(["battery", { parallel: [["lamp", "switch"], ["lamp"]] }]));
    expect([on.has("lamp1"), on.has("lamp2")]).toEqual([false, true]);
  });
});

describe("circuit layout", () => {
  for (const [name, o] of Object.entries(CASES)) {
    for (const slot of ["full", "left-half"]) {
      it(`${name} in ${slot} is clean: straight wires, no crossings, dots at junctions, nothing overlapping`, () => {
        const { geo, r } = lay(o, slot);
        expect(problems(geo, r)).toEqual([]);
      });
    }
  }

  it("reaches every part from the + terminal, round the loop", () => {
    for (const o of Object.values(CASES)) {
      const { geo } = lay(o);
      const node = graph(geo, true);
      for (const b of geo.bodies) for (const t of b.terminals) expect(node(t), b.id).toBe(node(geo.anchors.positive));
    }
  });

  it("puts an ammeter in series and a voltmeter across the part it names", () => {
    const { geo } = lay(CASES.meters);
    const wired = graph(geo, false);
    const a = geo.bodies.find((b) => b.id === "a1");
    const v = geo.bodies.find((b) => b.id === "v1");
    const bulb = geo.bodies.find((b) => b.id === "bulb");
    if (!a || !v || !bulb) throw new Error("missing part");
    expect(a.meter).toBe(false);
    // The voltmeter's two ends are wired straight to the bulb's two ends, and to nothing else's.
    expect(wired(v.terminals[0])).toBe(wired(bulb.terminals[0]));
    expect(wired(v.terminals[1])).toBe(wired(bulb.terminals[1]));
    expect(wired(v.terminals[0])).not.toBe(wired(v.terminals[1]));
    // The ammeter sits in the main loop, its ends on different wires: in series, not shorted.
    expect(wired(a.terminals[0])).not.toBe(wired(a.terminals[1]));
    const run = geo.runs[0].pts;
    const onRun = (p: Pt): boolean => run.slice(1).some((b, i) => { const q = run[i]; return (q[0] === b[0] && Math.abs(p[0] - b[0]) < 0.01 && p[1] >= Math.min(q[1], b[1]) && p[1] <= Math.max(q[1], b[1])) || (q[1] === b[1] && Math.abs(p[1] - b[1]) < 0.01 && p[0] >= Math.min(q[0], b[0]) && p[0] <= Math.max(q[0], b[0])); });
    expect(onRun(a.terminals[0]) && onRun(a.terminals[1])).toBe(true);
  });

  it("measures across a group and across the source by their ends", () => {
    const { geo } = lay(CASES.nested);
    const wired = graph(geo, false);
    const meter = (id: string): [Pt, Pt] => (geo.bodies.find((b) => b.id === id) as Geo["bodies"][number]).terminals;
    const group = meter("v2");
    expect(wired(group[0])).toBe(wired(geo.anchors.split1));
    expect(wired(group[1])).toBe(wired(geo.anchors.join1));
    const src = meter("v3");
    expect(wired(src[0])).toBe(wired(geo.anchors.negative));
    expect(wired(src[1])).toBe(wired(geo.anchors.positive));
  });

  it("puts + at the top of the source and sends current clockwise, diodes pointing along it", () => {
    for (const o of Object.values(CASES)) {
      const { geo } = lay(o);
      expect(geo.anchors.positive[1]).toBeLessThan(geo.anchors.negative[1]);
      const run = geo.runs[0].pts;
      // How far along the main loop a point lies.
      const along = (p: Pt): number => {
        let s = 0;
        for (let i = 1; i < run.length; i++) {
          const [a, b] = [run[i - 1], run[i]];
          const len = Math.hypot(b[0] - a[0], b[1] - a[1]);
          const on = Math.abs((b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])) < 0.5 && Math.hypot(p[0] - a[0], p[1] - a[1]) <= len + 0.5;
          if (on && Math.hypot(p[0] - a[0], p[1] - a[1]) <= len + 0.5 && (p[0] - a[0]) * (b[0] - a[0]) + (p[1] - a[1]) * (b[1] - a[1]) >= -0.5) return s + Math.hypot(p[0] - a[0], p[1] - a[1]);
          s += len;
        }
        return NaN;
      };
      for (const b of geo.bodies.filter((x) => !x.meter && x.id !== "supply" && x.id !== "battery" && x.id !== "cell")) {
        const [enter, leave] = [along(b.terminals[0]), along(b.terminals[1])];
        if (Number.isNaN(enter)) continue; // in an inner branch, off the main loop
        expect(enter, b.id).toBeLessThan(leave);
      }
    }
    // the main loop run starts at + and ends at -
    const { geo } = lay(CASES.led);
    expect(geo.runs[0].pts[0]).toEqual(geo.anchors.positive);
    expect(geo.runs[0].pts[geo.runs[0].pts.length - 1]).toEqual(geo.anchors.negative);
  });

  it("stops the flow at an open switch, and in an open branch only", () => {
    expect(lay({ parts: ["battery", "switch", "lamp"], flow: true }).geo.runs.every((r) => !r.on)).toBe(true);
    const { geo } = lay({ parts: ["battery", { parallel: [["lamp"], ["lamp", "switch"]] }], flow: true });
    expect(geo.runs[0].on).toBe(true);
    const branch = geo.runs.slice(1);
    expect(branch.some((r) => !r.on)).toBe(true);
  });

  it("has an anchor for every part, terminal and junction", () => {
    const { geo } = lay(CASES.largest);
    for (const id of ["supply", "source", "positive", "negative", "ground", "fuse1", "sw1", "lamp1", "r1", "led1", "motor1", "button1", "a1", "vr1", "c1", "buzzer1", "d1", "v1", "v2", "p1", "p2", "split1", "join1", "split2", "join2"]) {
      expect(geo.anchors, id).toHaveProperty(id);
    }
    // each part's anchor sits on its symbol
    for (const b of geo.bodies) {
      const [x, y] = geo.anchors[b.id];
      expect(x >= b.rect.x - 0.5 && x <= b.rect.x + b.rect.w + 0.5 && y >= b.rect.y - 0.5 && y <= b.rect.y + b.rect.h + 0.5, b.id).toBe(true);
    }
  });

  it("lays out any netlist it accepts cleanly (random netlists)", () => {
    let seed = 7;
    const rnd = (n: number): number => { seed = (seed * 1103515245 + 12345) % 2 ** 31; return Math.floor((seed / 2 ** 31) * n); };
    const kinds = ["resistor", "lamp", "led", "diode", "switch", "button", "capacitor", "fuse", "ammeter", "motor", "buzzer", "variable-resistor"];
    const part = (): unknown => (rnd(3) === 0 ? { type: kinds[rnd(kinds.length)], value: ["10 Ω", "2 A", "x", "330 Ω"][rnd(4)] } : kinds[rnd(kinds.length)]);
    let drawn = 0;
    const refused: string[] = [];
    for (let i = 0; i < 300; i++) {
      const parts: unknown[] = [["battery", "cell", "dc", "ac"][rnd(4)]];
      const len = 1 + rnd(7);
      let groups = 0;
      for (let j = 0; j < len; j++) {
        if (groups < 2 && rnd(4) === 0) {
          groups += 1;
          parts.push({ parallel: Array.from({ length: 2 + rnd(3) }, () => Array.from({ length: 1 + rnd(2) }, part)) });
        } else parts.push(part());
      }
      if (rnd(3) === 0) parts.push({ type: "voltmeter", across: "source" });
      if (rnd(3) === 0) parts.push({ type: "voltmeter", across: "r1" });
      try { parseNetlist({ parts }); } catch (e) { expect(e).toBeInstanceOf(Error); refused.push((e as Error).message.slice(0, 50)); continue; } // refused: fine
      for (const slot of ["full", "left-half"]) {
        let res: ReturnType<typeof lay>;
        try { res = lay({ parts }, slot); } catch (e) { expect((e as Error).message).toMatch(/too big/); continue; }
        drawn += 1;
        expect(problems(res.geo, res.r), JSON.stringify(parts)).toEqual([]);
      }
    }
    expect(drawn, refused.join("\n")).toBeGreaterThan(200);
  }, 30_000); // up to 600 layouts: close to the default 5 s even on an idle machine

  it("spaces flow marks evenly and moves them with the shift", () => {
    const pts: Pt[] = [[0, 0], [100, 0], [100, 100]];
    expect(marks(pts, 50, 0).map(([p]) => p)).toEqual([[0, 0], [50, 0], [100, 0], [100, 50]]);
    expect(marks(pts, 50, 10)[0][0]).toEqual([10, 0]);
    expect(marks(pts, 50, 0)[3][1]).toEqual([0, 1]);
  });
});

describe("kit.circuit", () => {
  it("draws through the kit, lays out with no notes and takes leaders by anchor", () => {
    const kit = new Kit(measure);
    const api = assetKitApi(kit);
    expect(runChunk("const c = kit.circuit({parts: ['battery', 'lamp'], flow: true}, {slot: 'left'}); kit.leader('the + end', c + '.positive'); kit.leader('glows', c + '.lamp1')", { kit: api })).toBeNull();
    expect(kit.check()).toEqual([]);
  });

  it("names the anchor it does not have", () => {
    const kit = new Kit(measure);
    const err = runChunk("const c = kit.circuit(['battery', 'lamp']); kit.leader('x', c + '.lamp2')", { kit: assetKitApi(kit) });
    expect(err).toMatch(/no anchor "lamp2".*lamp1/);
  });
});
