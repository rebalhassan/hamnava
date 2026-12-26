// kit.circuit: a schematic drawn from a netlist. The model lists the parts round the loop; the kit picks the
// symbols, lays out every wire and places each value, so it never gives a coordinate.
import type { Asset2d } from "../../asset";
import type { AssetCard } from "../../card";
import { type Kit, type Place, type Pt, type Rect, COLORS, clamp01, drawLabel, line, poly } from "../../../kit";
import { type Geo, layoutCircuit } from "./layout";
import { type Netlist, conducting, parseNetlist } from "./netlist";
import { drawGround } from "./symbols";

export const card: AssetCard = {
  id: "circuit",
  call: "kit.circuit",
  mode: "2d",
  kind: "part",
  domain: "electronics",
  summary: "A circuit schematic from a list of parts round a loop, with parallel branches, meters and optional current flow.",
  aliases: [
    "circuit diagram", "schematic", "electric circuit", "series circuit", "parallel circuit", "wiring diagram",
    "battery and bulb", "LED circuit", "ammeter", "voltmeter", "resistor", "switch", "current flow",
  ],
  answers: [
    "why does my LED need a resistor",
    "how do christmas lights stay on when one bulb breaks",
    "why does the light go off when I flip the switch",
    "how do I measure the voltage across a bulb",
  ],
  anchors: [
    { name: "positive", note: "the source's + terminal, where conventional current leaves" },
    { name: "negative", note: "the source's - terminal, where current returns" },
    { name: "source", note: "the battery, cell or supply" },
    { name: "battery", note: "the battery, by its id (a cell is 'cell', a dc or ac supply 'supply')" },
    { name: "sw1", note: "the first switch; every part is an anchor by its id" },
    { name: "r1", note: "the first resistor (r2, r3 next)" },
    { name: "led1", note: "the first LED" },
  ],
  params: [
    { name: "parts", note: "the loop in the order current meets it, with one source: 'battery', 'cell', 'dc', 'ac', 'resistor', 'variable-resistor', 'lamp', 'led', 'diode', 'switch', 'button', 'capacitor', 'fuse', 'ammeter', 'motor', 'buzzer', 'ground' (last). An entry may be an object {type, id, value} like {type: 'resistor', value: '330 Ω'} or {type: 'battery', volts: 9}" },
    { name: "{parallel: [[...], [...]]}", note: "an entry that splits into 2-4 branches of 1-3 parts each; gets id p1, p2 and anchors split1, join1 (where it splits and rejoins)" },
    { name: "{type: 'voltmeter', across: 'r1'}", note: "a voltmeter across a part (or a group 'p1', or the 'battery'), drawn outside the loop; anchor v1. An ammeter goes in the loop" },
    { name: "closed", note: "switch or button: true closes it (default open, so no current)" },
    { name: "reverse", note: "diode or LED: true turns it against the current, so it blocks" },
    { name: "cells", note: "battery: cells shown", range: [2, 4], default: "2" },
    { name: "flow", note: "true animates conventional current (+ to -), 'electron' animates electrons (- to +); stops where the loop is open" },
    { name: "style", note: "'iec' box resistors (default) or 'us' zigzag" },
    { name: "ids", note: "parts are named r1, r2, vr1, lamp1, led1, d1, sw1, button1, c1, fuse1, a1 (ammeter), v1 (voltmeter), motor1, buzzer1; pass id to name one" },
  ],
  facts: "Conventional current leaves the + terminal (the long plate of a cell) and runs clockwise. A diode or LED triangle points anode to cathode, the way current passes; reversed, it blocks. An ammeter is in series, a voltmeter in parallel across what it measures. Parallel branches share the voltage; one open branch leaves the others lit. A capacitor blocks steady DC. Lamps are a circle with a cross (IEC); resistors are boxes (IEC) or zigzags (US).",
  example: "const c = kit.circuit({parts: ['battery', 'switch', {type: 'resistor', value: '330 Ω'}, 'led']}); kit.leader('limits the current', c + '.r1')",
};

type Opts = Place & Record<string, unknown>;

/** A schematic of the loop in `o.parts`; see the card. */
export function circuit(kit: Kit, o?: unknown, more?: unknown): string {
  const net: Netlist = parseNetlist(o);
  const opts = (o && typeof o === "object" && !Array.isArray(o) ? o : {}) as Opts;
  const extra = (more && typeof more === "object" && !Array.isArray(more) ? more : {}) as Opts;
  const place: Place = {};
  for (const key of ["id", "slot", "at", "span", "delay", "near", "side"] as const) {
    const v = extra[key] ?? opts[key];
    if (v !== undefined) (place as Record<string, unknown>)[key] = v;
  }
  const on = conducting(net);
  const moving = net.flow !== "none";
  const ac = net.source.type === "ac";
  const dur = 1;
  const cache = new Map<string, Geo>();
  return kit.add("circuit", [o, more], place, dur, (r) => {
    const key = JSON.stringify(r);
    const geo = cache.get(key) ?? layoutCircuit(net, r, (s, x, cy, t) => kit.text(kit.measure, s, x, cy, t), on);
    cache.set(key, geo);
    const k = geo.k;
    const ink = COLORS.ink;
    const width = Math.max(2, 3 * k);
    const solid = geo.bodies.map((b) => grow(b.rect, 3));
    return {
      bounds: geo.bounds, texts: geo.texts, anchors: geo.anchors,
      hull: [[geo.bounds.x, geo.bounds.y], [geo.bounds.x + geo.bounds.w, geo.bounds.y], [geo.bounds.x + geo.bounds.w, geo.bounds.y + geo.bounds.h], [geo.bounds.x, geo.bounds.y + geo.bounds.h]],
      draw: (c, p, t) => {
        c.globalAlpha = clamp01(p * 1.4);
        for (const w of geo.wires) line(c, w, ink, width);
        c.fillStyle = ink;
        for (const [x, y] of geo.dots) { c.beginPath(); c.arc(x, y, Math.max(3.5, 5 * k), 0, Math.PI * 2); c.fill(); }
        if (geo.ground) drawGround(c, geo.ground, k);
        for (const b of geo.bodies) {
          c.save();
          b.shape.draw(c, b.P, { lit: moving && on.has(b.id), k, style: net.style });
          c.restore();
        }
        for (const tb of geo.texts) drawLabel(c, tb, clamp01(p * 1.4));
        if (!moving || t < dur) return;
        c.globalAlpha = clamp01((t - dur) * 2);
        const gap = 46 * k;
        const shift = ac ? 18 * k * Math.sin((t - dur) * 3) : ((t - dur) * 70 * k) % gap;
        const electron = net.flow === "electron";
        for (const run of geo.runs) {
          if (!run.on) continue;
          for (const [pt, dir] of marks(run.pts, gap, electron ? -shift : shift)) {
            if (solid.some((s) => inside(pt, s)) || geo.still.some((s) => inside(pt, grow(s, 2)))) continue;
            if (electron || ac) {
              c.fillStyle = electron ? COLORS.blue : COLORS.copper;
              c.beginPath(); c.arc(pt[0], pt[1], 4.5 * k, 0, Math.PI * 2); c.fill();
            } else {
              const s = 7 * k;
              const [dx, dy] = dir;
              poly(c, [[pt[0] + dx * s, pt[1] + dy * s], [pt[0] - dx * s - dy * s * 0.8, pt[1] - dy * s + dx * s * 0.8], [pt[0] - dx * s + dy * s * 0.8, pt[1] - dy * s - dx * s * 0.8]], COLORS.copper);
            }
          }
        }
      },
    };
  }, "full", true, moving);
}

const grow = (r: Rect, d: number): Rect => ({ x: r.x - d, y: r.y - d, w: r.w + 2 * d, h: r.h + 2 * d });
const inside = (p: Pt, r: Rect): boolean => p[0] >= r.x && p[0] <= r.x + r.w && p[1] >= r.y && p[1] <= r.y + r.h;

/** Points every `gap` along the polyline, moved on by `shift`, each with the unit direction of its segment. */
export function marks(pts: Pt[], gap: number, shift: number): [Pt, Pt][] {
  const out: [Pt, Pt][] = [];
  let walked = 0;
  const first = ((shift % gap) + gap) % gap;
  for (let i = 1; i < pts.length; i++) {
    const [a, b] = [pts[i - 1], pts[i]];
    const len = Math.hypot(b[0] - a[0], b[1] - a[1]);
    if (len < 0.01) continue;
    const dir: Pt = [(b[0] - a[0]) / len, (b[1] - a[1]) / len];
    let s = first + Math.ceil((walked - first) / gap) * gap - walked;
    for (; s < len; s += gap) out.push([[a[0] + dir[0] * s, a[1] + dir[1] * s], dir]);
    walked += len;
  }
  return out;
}

export const asset: Asset2d = {
  card,
  build: circuit,
  gallery: [
    // the simplest LED loop, current flowing
    "const c = kit.circuit({parts: [{type: 'battery', volts: 9}, {type: 'resistor', value: '330 Ω'}, 'led'], flow: true}); kit.leader('limits the current', c + '.r1'); kit.leader('lights up', c + '.led1')",
    // series vs parallel lamps, with current flowing
    "kit.title('Series and parallel'); kit.circuit({parts: ['battery', 'lamp', 'lamp'], flow: true}, {slot: 'left-half'}); kit.circuit({parts: ['battery', {parallel: [['lamp'], ['lamp']]}], flow: true}, {slot: 'right-half'})",
    // both meters, values, leaders by anchor
    "const c = kit.circuit({parts: [{type: 'battery', volts: 6, cells: 3}, 'switch', {type: 'ammeter', value: '0.2 A'}, {type: 'lamp', id: 'bulb'}, {type: 'resistor', ohms: 10}, {type: 'voltmeter', across: 'bulb', value: '4 V'}]}); kit.leader('in series', c + '.a1'); kit.leader('in parallel', c + '.v1'); kit.leader('+ terminal', c + '.positive')",
    // an open switch stops the flow; the LED stays dark
    "const c = kit.circuit({parts: [{type: 'cell', value: '1.5 V'}, {type: 'switch', closed: false}, 'resistor', 'led'], flow: 'electron', style: 'us'}, {slot: 'left'}); kit.leader('open: no current', c + '.sw1')",
    // the largest circuit allowed
    "kit.circuit({parts: [{type: 'dc', value: '12 V'}, {type: 'fuse', value: '3 A'}, {type: 'switch', closed: true}, {parallel: [[{type: 'lamp', value: '6 W'}], ['resistor', 'led'], [{type: 'motor'}, 'button']]}, 'ammeter', {parallel: [['variable-resistor'], [{type: 'capacitor', value: '100 µF'}]]}, 'buzzer', 'diode', 'ground', {type: 'voltmeter', across: 'p1'}, {type: 'voltmeter', across: 'supply'}], flow: true})",
  ],
};
