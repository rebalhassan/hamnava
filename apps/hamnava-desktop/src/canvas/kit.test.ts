import { describe, expect, it } from "vitest";
import schema from "../../../../crates/hamnava-agent/src/schema.rs?raw";
import prompt from "../../../../crates/hamnava-core/src/prompt.rs?raw";
import { COLORS, Kit, PAPER, SLOTS, TEXT_COLORS, contrast, hullHits, kitApi, overlap, runs, wordCount } from "./kit";

// About as wide as a real sans: 0.55 of the font size per character.
const measure = (text: string, font: string): number => text.length * Number(/(\d+(?:\.\d+)?)px/.exec(font)?.[1] ?? 16) * 0.55;

/** A 2D context that accepts every call and records any number that isn't finite. */
function recorder(): { c: CanvasRenderingContext2D; bad: string[] } {
  const bad: string[] = [];
  const target: Record<string, unknown> = { measureText: (s: string) => ({ width: s.length * 10 }) };
  const c = new Proxy(target, {
    get: (t, key) => (key in t ? t[key as string] : (...args: unknown[]) => {
      for (const a of args) if (typeof a === "number" && !Number.isFinite(a)) bad.push(`${String(key)}(${args.join(", ")})`);
    }),
    set: (t, key, value) => { t[key as string] = value; return true; },
  });
  return { c: c as unknown as CanvasRenderingContext2D, bad };
}

describe("kit", () => {
  it("draws every part with finite numbers at every point of its animation", () => {
    const kit = new Kit(measure);
    kit.title("microstrip");
    kit.layers([{ label: "FR-4", note: "ε_{r} ≈ 4.3" }, { color: "copper", weight: 0.08 }], { slot: "full" });
    const trace = kit.block3d({ slot: "full", at: [0.3, 0.25], span: [0.3, 0.3] });
    kit.dimension(trace, "depth", "L");
    kit.leader("σ = 5.8 × 10^{7} S/m", trace, { name: "copper", color: "copper", slot: "full", at: [0.75, 0.08], span: [0.5, 0.12] });
    kit.axes3d({ slot: "full", at: [0.05, 0.1], span: [0.1, 0.2] });
    kit.caption("two traces on a board");
    const { c, bad } = recorder();
    for (const t of [0, 0.1, 0.5, 1, 5]) kit.render(c, t);
    expect(bad).toEqual([]);
    expect(kit.check()).toEqual([]);

    const other = new Kit(measure);
    const a = other.box("solver", { slot: "title" });
    const b = other.plot((x) => Math.exp(-x * x), { slot: "bottom-left", x: [-3, 3], dots: 20, ghost: true, label: "time domain" });
    other.arrow(a, b, { elbow: true });
    other.wave({ slot: "bottom-right", pair: true, label: "E", label2: "B" });
    other.charge("+", { slot: "top-left" });
    other.charge("-", { slot: "top-right", field: false });
    other.arrow([10, 10], [10, 10]); // zero length
    for (const t of [0, 0.3, 1, 10]) other.render(c, t);
    expect(bad).toEqual([]);
  });

  it("stacks parts that share a slot top to bottom", () => {
    const kit = new Kit(measure);
    kit.label("one", { slot: "left" });
    kit.label("two", { slot: "left" });
    kit.label("three", { slot: "left" });
    expect(kit.check()).toEqual([]);
  });

  it("moves text off other text to the nearest free spot", () => {
    const kit = new Kit(measure);
    kit.label("first label", { id: "a", slot: "center", at: [0.5, 0.5] });
    kit.label("second label", { id: "b", slot: "center", at: [0.5, 0.5] });
    expect(kit.check()).toEqual([]);
  });

  it("moves a label off a solid part, and puts a near label beside its part on the side asked", () => {
    const kit = new Kit(measure);
    const plate = kit.block3d({ id: "plate", slot: "center", at: [0.5, 0.5], span: [0.6, 0.5] });
    kit.label("copper", { slot: "center", at: [0.5, 0.5] });
    expect(kit.check()).toEqual([]);
    const fresh = new Kit(measure);
    fresh.block3d({ id: "plate", slot: "center", at: [0.5, 0.5], span: [0.6, 0.5] });
    fresh.label("metal plate", { id: "m", near: plate, side: "left" });
    expect(fresh.check()).toEqual([]);
    type Box = { x: number; w: number };
    const at = (k: Kit, id: string): Box => (k as unknown as { items: { id: string; built: { bounds: Box } }[] })
      .items.find((i) => i.id === id)?.built.bounds as Box;
    expect(at(fresh, "m").x + at(fresh, "m").w).toBeLessThanOrEqual(at(fresh, "plate").x);
  });

  it("labels the capacitor that failed five times in a row without a complaint", () => {
    // The layout of a real failed run: labels written on the plates, two plate labels in one spot, a long box name.
    const kit = new Kit(measure);
    const top = kit.block3d({ id: "top", slot: "center", at: [0.5, 0.3], span: [0.8, 0.2], size: [3, 0.2, 1] });
    const bottom = kit.block3d({ id: "bottom", slot: "center", at: [0.5, 0.7], span: [0.8, 0.2], size: [3, 0.2, 1] });
    kit.label("metal plate", { slot: "center", at: [0.5, 0.3] });
    kit.label("+ plate", { near: top });
    kit.label("− plate", { near: bottom });
    kit.label("dielectric", { slot: "center", at: [0.5, 0.5], span: [0.1, 0.1] });
    kit.box("Battery / voltage source", { slot: "left", at: [0.5, 0.5], span: [0.3, 0.2] });
    kit.leader("charges can move inside the metal", top);
    expect(kit.check()).toEqual([]);
  });

  it("draws the capacitor a real run failed on: place as a second object, edge boxes, a resent caption", () => {
    const kit = new Kit(measure);
    const run = (code: string): string[] => {
      const snap = kit.mark();
      new Function("kit", code)(kitApi(kit));
      return kit.notes(snap);
    };
    run(`kit.title('How a capacitor stores charge');
      kit.caption('A capacitor does not create charge. It separates equal and opposite charge on two conductors.');`);
    const notes = run(`
      kit.title('How a capacitor stores charge');
      kit.caption('A capacitor separates equal and opposite charge onto two conductors.');
      const p1 = kit.block3d({size:[2.0,0.16,1.3], color:'red'}, {id:'plate1', slot:'left-half', at:[0.28,0.50], span:[0.30,0.16]});
      const p2 = kit.block3d({size:[2.0,0.16,1.3], color:'blue'}, {id:'plate2', slot:'right-half', at:[0.72,0.50], span:[0.30,0.16]});
      kit.leader('positive plate', p1, {color:'red', near:p1, side:'below'});
      kit.leader('negative plate', p2, {color:'blue', near:p2, side:'below'});
      kit.arrow(p1, p2, {label:'electric field'});
      kit.box('1. connect battery', {slot:'top-left', at:[0.16,0.18], span:[0.28,0.12]});
      kit.box('2. electrons leave one plate', {slot:'top-right', at:[0.84,0.18], span:[0.32,0.12]});
      kit.box('3. opposite charge builds up', {slot:'bottom-left', at:[0.20,0.82], span:[0.32,0.12]});
      kit.box('4. field stores energy', {slot:'bottom-right', at:[0.80,0.82], span:[0.26,0.12]});`);
    expect(notes).toEqual([]);
    expect(kit.check()).toEqual([]);
    expect(kit.size).toBe(11);
  });

  it("flags text cut at the length cap instead of drawing it cut", () => {
    const kit = new Kit(measure);
    kit.caption("word ".repeat(30));
    expect(kit.check().join()).toMatch(/too long/);
  });

  it("rejects text too long for its whole slot, and faint text", () => {
    const kit = new Kit(measure);
    kit.label("a sentence far too long to fit the board ".repeat(4), { slot: "left" });
    kit.label("pale", { slot: "right", color: "substrate" });
    const issues = kit.check().join();
    expect(issues).toMatch(/too long/);
    expect(issues).toMatch(/too faint/);
  });

  it("lets text run wider than its span, up to its slot", () => {
    const kit = new Kit(measure);
    kit.label("dielectric", { slot: "left", at: [0.5, 0.5], span: [0.05, 0.1] });
    expect(kit.check()).toEqual([]);
  });

  it("lets text sit in the empty corner of an oblique block's box", () => {
    const kit = new Kit(measure);
    const id = kit.block3d({ slot: "center", at: [0.5, 0.5], span: [1, 0.5], size: [1, 0.2, 2] });
    const corner = { x: 0, y: 0, w: 1, h: 1 };
    kit.label("L", { slot: "center", at: [0.08, 0.3], span: [0.1, 0.1] });
    expect(kit.check().filter((s) => s.includes(id))).toEqual([]);
    expect(hullHits([[0, 0], [10, 0], [0, 10]], { ...corner, x: 8, y: 8, w: 4, h: 4 }, 0)).toBe(false);
    expect(hullHits([[0, 0], [10, 0], [0, 10]], { ...corner, x: 1, y: 1, w: 4, h: 4 }, 0)).toBe(true);
  });

  it("rejects a line through another part, but not through the parts it joins or a backdrop", () => {
    const kit = new Kit(measure);
    kit.layers([{ label: "ground" }], { slot: "bottom-left" });
    const a = kit.box("a", { slot: "left", at: [0.5, 0.1], span: [0.5, 0.15] });
    const b = kit.box("b", { slot: "left", at: [0.5, 0.9], span: [0.5, 0.15] });
    kit.arrow(a, b);
    expect(kit.check()).toEqual([]);
    kit.charge("+", { id: "q", slot: "left", at: [0.5, 0.5], span: [0.4, 0.3] });
    expect(kit.check().join()).toMatch(/arrow4 runs through q/);
  });

  it("uses the whole tall board for free placement, including below the caption slot", () => {
    const kit = new Kit(measure, { width: 720, height: 1280 });
    kit.charge("+", { id: "charge", slot: "free", at: [0.8, 0.97], span: [0.05, 0.05] });
    const part = kit.mark().items[0].built!.bounds;
    expect(part.x).toBeGreaterThan(360);
    expect(part.x + part.w).toBeLessThan(720);
    expect(part.y + part.h / 2).toBeCloseTo(1241.6);
    expect(part.y + part.h).toBeLessThan(1280);
    expect(kit.check()).toEqual([]);
  });

  it("rejects shapes off the board", () => {
    const kit = new Kit(measure);
    kit.block3d({ slot: "right", at: [1, 1], span: [1, 1] });
    expect(kit.check().join()).toMatch(/runs off the board/);
  });

  it("rolls back to a snapshot, so a failed element leaves nothing behind", () => {
    const kit = new Kit(measure);
    kit.title("kept");
    const snap = kit.mark();
    kit.label("dropped");
    kit.rollback(snap);
    expect(kit.size).toBe(1);
    expect(() => kit.label("again", { id: "label2" })).not.toThrow();
  });

  it("keeps every part and notes only the problems the new parts are in", () => {
    const kit = new Kit(measure);
    kit.label("pale old", { id: "old", slot: "left", color: "substrate" });
    const snap = kit.mark();
    kit.label("fine", { id: "ok", slot: "right" });
    kit.block3d({ id: "off", slot: "right", at: [1, 1], span: [1, 1] });
    const notes = kit.notes(snap);
    expect(notes.join()).toMatch(/off runs off the board/);
    expect(notes.join()).not.toMatch(/pale old/);
    expect(kit.size).toBe(3);
  });

  it("points at the part in a slot named as a target, and names the parts when a target is unknown", () => {
    const kit = new Kit(measure);
    const w = kit.wave({ pair: true });
    kit.box("travel direction", { id: "dir", slot: "top-right" });
    expect(() => kit.arrow(w, "top-right")).not.toThrow();
    expect(() => kit.label("E", { near: "pair" })).toThrow(/no part "pair".*parts on the board: wave1, dir/);
    expect(() => kit.arrow("pair", "dir")).toThrow(/parts on the board: wave1, dir/);
  });

  it("leaves room above and below a wave given no place", () => {
    const kit = new Kit(measure);
    kit.wave({ id: "w" });
    const b = (kit as unknown as { items: { built: { bounds: { y: number; h: number } } }[] }).items[0].built.bounds;
    expect(b.y).toBeGreaterThan(SLOTS.full.y + 60);
    expect(b.y + b.h).toBeLessThan(SLOTS.full.y + SLOTS.full.h - 60);
  });

  it("rejects an arrow from a part to itself", () => {
    const kit = new Kit(measure);
    kit.box("wave", { id: "wave" });
    expect(() => kit.arrow("wave", "wave", { label: "propagation" })).toThrow(/two different ends.*kit.leader/);
  });

  it("adds a part sent twice once, and replaces a part sent again under its id", () => {
    const kit = new Kit(measure);
    expect(kit.label("same", { slot: "left" })).toBe(kit.label("same", { slot: "left" }));
    expect(kit.size).toBe(1);
    kit.label("old", { id: "t", slot: "right" });
    kit.label("new", { id: "t", slot: "right" });
    expect(kit.size).toBe(2);
  });

  it("explains bad input in words the model can act on", () => {
    const kit = new Kit(measure);
    expect(() => kit.label("x", { slot: "middle" })).toThrow(/unknown slot "middle": use one of title, caption/);
    expect(() => kit.label("x", { color: "pink" })).toThrow(/unknown color "pink"/);
    expect(() => kit.label("x", { at: [2, 0] })).toThrow(/between 0 and 1/);
    expect(() => kit.label("x", { near: "ghost" })).toThrow(/no part "ghost" to put this near/);
    expect(() => kit.label("x", { side: "under" as never })).toThrow(/side must be one of/);
    expect(() => kit.arrow("nope", [0, 0])).toThrow(/no part "nope"/);
    expect(() => kit.plot((x) => 1 / x, { x: [0, 1] })).toThrow(/gave Infinity at x = 0/);
    kit.block3d({ id: "b" });
    expect(() => kit.dimension("b", "diagonal", "d")).toThrow(/no edge "diagonal": use width, height, depth/);
    expect(kit.size).toBe(1);
  });

  it("starts each part after the last has half drawn, from the canvas clock", () => {
    const kit = new Kit(measure);
    kit.now = 10;
    kit.title("a");
    kit.label("b");
    expect(kit.animating(10.2)).toBe(true);
    expect(kit.animating(12)).toBe(false);
    kit.wave();
    expect(kit.animating(1e6)).toBe(true);
  });

  it("keeps text colours readable on paper and slots on the board", () => {
    for (const name of TEXT_COLORS) expect(contrast(COLORS[name], PAPER)).toBeGreaterThanOrEqual(3);
    for (const r of Object.values(SLOTS)) {
      expect(r.x >= 0 && r.y >= 0 && r.x + r.w <= 1280 && r.y + r.h <= 720).toBe(true);
    }
  });

  it("raises and lowers ^{} and _{} runs", () => {
    expect(runs("10^{7} S")).toEqual([
      { s: "10", shift: 0, scale: 1 }, { s: "7", shift: -0.4, scale: 0.62 }, { s: " S", shift: 0, scale: 1 },
    ]);
    expect(runs("ε_r").map((r) => r.s)).toEqual(["ε", "r"]);
    expect(runs("a^{b").map((r) => r.s).join("")).toBe("a^{b");
  });

  describe("template boards", () => {
    const note = "the water molecules gain energy and move faster";
    const card = (i: number): { name: string; note: string } => ({ name: `Stage number ${i}`, note });
    const clean = (make: (kit: Kit) => unknown): Kit => {
      const kit = new Kit(measure);
      make(kit);
      const { c, bad } = recorder();
      for (const t of [0, 0.2, 1, 10]) kit.render(c, t);
      expect(bad).toEqual([]);
      expect(kit.check()).toEqual([]);
      return kit;
    };
    const list = (n: number): { name: string; note: string }[] => Array.from({ length: n }, (_, i) => card(i + 1));

    it("lays out every size of every template with nothing overlapping or off the board", () => {
      for (let n = 2; n <= 6; n++) {
        clean((k) => k.steps({ title: "How it works", steps: list(n), caption: "one line on what it shows" }));
        clean((k) => k.steps({ steps: list(n).map((e) => e.name) }));
        clean((k) => k.hub({ title: "A web app", center: { name: "Server", note: "answers requests" }, parts: list(n).map((e) => ({ ...e, link: "asks" })) }));
        clean((k) => k.hub({ center: "Server", parts: list(n), flow: "in" }));
      }
      for (let n = 3; n <= 6; n++) clean((k) => k.cycle({ title: "The water cycle", steps: list(n), center: "water cycle", caption: "it repeats" }));
      for (let n = 2; n <= 7; n++) clean((k) => k.stack({ title: "Network layers", layers: list(n) }));
      clean((k) => k.compare({
        title: "AC vs DC",
        left: { name: "AC", points: ["direction flips 50 times a second", "easy to step up or down", "used in the mains"] },
        right: { name: "DC", points: ["flows one way", "what batteries give", "used inside electronics"] },
        caption: "Both move charge; only AC changes direction.",
      }));
    });

    it("returns the card ids in order, numbers steps, and joins them with arrows", () => {
      const kit = new Kit(measure);
      expect(kit.steps({ steps: ["a", "b", "c"] })).toEqual(["step1", "step2", "step3"]);
      expect(kit.size).toBe(5);
      expect(new Kit(measure).hub({ center: "c", parts: ["x", "y"] })).toEqual(["hub", "part1", "part2"]);
      expect(new Kit(measure).compare({ left: "x", right: "y" })).toEqual(["left", "right"]);
    });

    it("reads cards the way small models write them", () => {
      const kit = new Kit(measure);
      const api = kitApi(kit) as unknown as Record<string, (o: unknown) => string[]>;
      expect(api.steps([{ title: "Heat", description: "water warms" }, { label: "Boil" }, { text: "Steam" }])).toHaveLength(3);
      expect(new Kit(measure).compare({ sides: [{ name: "a", bullets: ["x"] }, "b"], } as never)).toHaveLength(2);
      expect(kit.check()).toEqual([]);
    });

    it("notes a card whose text cannot fit, and explains a bad template call", () => {
      const kit = new Kit(measure);
      kit.cycle({ steps: [{ name: "a", note: "word ".repeat(80) }, "b", "c"] });
      expect(kit.check().join()).toMatch(/in stage1 is too long/);
      const bad = new Kit(measure);
      expect(() => bad.steps({ steps: ["only one"] })).toThrow(/steps must be a list of 2 to 6 items/);
      expect(() => bad.steps({} as never)).toThrow(/steps must be a list/);
      expect(() => bad.hub({ center: {} as never, parts: ["a", "b"] })).toThrow(/each center is a name/);
      expect(() => bad.compare({ left: "a" } as never)).toThrow(/compare takes/);
      expect(() => bad.steps({ steps: ["a", "b"], color: "pink" })).toThrow(/unknown color "pink"/);
      expect(bad.size).toBe(0);
    });
  });

  it("has every part the canvas tool and the agent prompt tell the model about", () => {
    const told = [schema, prompt].flatMap((text) => [...text.matchAll(/kit\.(\w+)\(/g)].map((m) => m[1]));
    const api = kitApi(new Kit(measure));
    expect(told).toContain("leader");
    for (const name of ["steps", "cycle", "compare", "hub", "stack"]) {
      expect([schema, prompt].join("\n")).not.toContain(`kit.${name}`);
      expect(api).toHaveProperty(name);
    }
    for (const name of new Set(told)) expect(api, `kit.${name}`).toHaveProperty(name);
  });

  describe("anchors", () => {
    it("points a leader at a named anchor", () => {
      const kit = new Kit(measure);
      const w = kit.wave({ pair: true });
      expect(() => kit.leader("peak field", `${w}.crest`)).not.toThrow();
      expect(() => kit.leader("E", `${w}.e`)).not.toThrow();
    });

    it("suggests the nearest anchor for a typo", () => {
      const kit = new Kit(measure);
      const w = kit.wave();
      expect(() => kit.leader("x", `${w}.crst`)).toThrow(/did you mean crest/);
    });

    it("prefers a real id that contains a dot", () => {
      const kit = new Kit(measure);
      kit.box("v2", { id: "wave.v2" });
      expect(() => kit.leader("x", "wave.v2")).not.toThrow();
    });

    it("suggests the nearest part id", () => {
      const kit = new Kit(measure);
      kit.box("a", { id: "wave1" });
      expect(() => kit.leader("x", "wav1")).toThrow(/did you mean wave1/);
    });

    it("joins an arrow from one anchor to another part", () => {
      const kit = new Kit(measure);
      const b = kit.block3d({ slot: "left" });
      const box = kit.box("heat", { slot: "right" });
      expect(() => kit.arrow(`${b}.top`, box)).not.toThrow();
    });

    const table: [string, (kit: Kit) => string, string[]][] = [
      ["wave", (k) => k.wave({ pair: true }), ["crest", "trough", "start", "end", "e", "b"]],
      ["charge", (k) => k.charge("+"), ["center", "top", "bottom", "left", "right"]],
      ["block3d", (k) => k.block3d(), ["top", "front", "side", "base"]],
      ["layers", (k) => k.layers([{ label: "air" }, { label: "ground" }]), ["top", "bottom", "band1", "band2"]],
      ["plot", (k) => k.plot((x) => Math.sin(x * 6)), ["origin", "start", "end", "peak", "trough"]],
      ["axes3d", (k) => k.axes3d(), ["x", "y", "z"]],
    ];
    for (const [part, make, names] of table) {
      it(`resolves every anchor on ${part}`, () => {
        for (const name of names) {
          const kit = new Kit(measure);
          const id = make(kit);
          expect(() => kit.leader("note", `${id}.${name}`), `${part}.${name}`).not.toThrow();
        }
      });
    }
  });

  it("gives element code the parts only", () => {
    const api = kitApi(new Kit(measure));
    expect(Object.keys(api)).toContain("block3d");
    expect(api).not.toHaveProperty("rollback");
    expect(api).not.toHaveProperty("render");
  });
});

describe("kit text for composed diagrams", () => {
  it("counts words the way Simplified Technical English does, not numbering or marks", () => {
    expect(wordCount("1. Open the connection")).toBe(3);
    expect(wordCount("Battery / voltage source")).toBe(3);
    expect(wordCount("hello + options")).toBe(2);
  });

  it("notes text over its word limit, naming the part and the limit", () => {
    const kit = new Kit(measure);
    const a = kit.box("Client sends version, ciphers, random, key share", { id: "hello" });
    const b = kit.box("Server", { slot: "right" });
    kit.arrow(a, b, { label: "sends its options and a key" });
    kit.leader("Each neuron computes a weighted sum, adds a bias, then applies a nonlinearity", b);
    const notes = kit.check().join("\n");
    expect(notes).toMatch(/in hello has 7 words, more than 4/);
    expect(notes).toMatch(/has 6 words, more than 3/);
    expect(notes).toMatch(/has 13 words, more than 10/);
  });

  it("keeps text within its word limits free of word notes", () => {
    const kit = new Kit(measure);
    kit.title("How TLS starts");
    const a = kit.box("Client hello", { slot: "left" });
    const b = kit.box("Server hello", { slot: "right" });
    kit.arrow(a, b, { label: "key share" });
    kit.leader("The client proposes ciphers and a key", a);
    kit.caption("Both sides agree on keys before any data moves.");
    expect(kit.check().join()).not.toMatch(/words, more than/);
  });

  it("wraps a long leader note into a short block instead of one line across the board", () => {
    const kit = new Kit(measure);
    const b = kit.box("Layer", { slot: "center" });
    kit.leader("early layers respond to simple local patterns like edges", b);
    const { texts } = (kit as unknown as { items: { kind: string; built: { texts: { rect: { w: number } }[] } }[] })
      .items.find((i) => i.kind === "leader")!.built;
    expect(texts.length).toBeGreaterThan(1);
    expect(Math.max(...texts.map((t) => t.rect.w))).toBeLessThanOrEqual(300);
  });

  it("keeps arrow labels off each other when arrows run side by side", () => {
    const kit = new Kit(measure);
    const a = kit.box("Layer 1", { slot: "free", at: [0.3, 0.45], span: [0.12, 0.1] });
    const b = kit.box("Layer 2", { slot: "free", at: [0.3, 0.55], span: [0.12, 0.1] });
    const c = kit.box("Parts", { slot: "free", at: [0.6, 0.5], span: [0.12, 0.1] });
    kit.arrow(a, c, { label: "combines" });
    kit.arrow(b, c, { label: "builds" });
    const labels = (kit as unknown as { items: { kind: string; built: { texts: { rect: { x: number; y: number; w: number; h: number } }[] } }[] })
      .items.filter((i) => i.kind === "arrow").map((i) => i.built.texts[0].rect);
    expect(overlap(labels[0], labels[1])).toBe(false);
  });

  it("draws a coloured box in its colour, and keeps a plain box for an unknown colour", () => {
    const kit = new Kit(measure);
    expect(() => kit.box("Input", { color: "blue" })).not.toThrow();
    expect(() => kit.box("Output", { color: "lightblue" })).not.toThrow();
  });
});
