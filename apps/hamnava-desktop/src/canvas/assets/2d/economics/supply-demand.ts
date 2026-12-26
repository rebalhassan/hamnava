// Supply and demand: the textbook market diagram, price up the side and quantity along the bottom. Straight
// curves in price units 0-11, so the equilibrium, every shift and every price control are worked out exactly.
import type { Asset2d } from "../../asset";
import type { AssetCard } from "../../card";
import { type Kit, type Place, type Pt, type TextBox, COLORS, arrowLine, drawLabel, line, partial, tint, union } from "../../../kit";
import { area, axisStrokes, dashed, dot, drawAxes, fitsIn, flag, frame, knockout, middle, num, options, settle, stage, str, ticks } from "./graph";

export const card: AssetCard = {
  id: "supply-demand",
  call: "kit.supplyDemand",
  mode: "2d",
  kind: "part",
  domain: "economics",
  summary: "Supply and demand graph: curves, equilibrium price and quantity, shifts, price ceilings and floors, surplus.",
  aliases: ["supply and demand", "market equilibrium", "demand curve", "supply curve", "price ceiling", "price floor", "shortage", "consumer surplus", "law of demand", "market price"],
  answers: [
    "why did egg prices go up so much",
    "what happens when rent control caps rents",
    "why does a minimum wage cause unemployment",
    "how is the price of something decided",
  ],
  anchors: [
    { name: "equilibrium", note: "where the first supply and demand curves cross (P*, Q*)" },
    { name: "newEquilibrium", note: "where the curves cross after a shift (the equilibrium when nothing shifts)" },
    { name: "demand", note: "on the first demand curve, upper part" },
    { name: "supply", note: "on the first supply curve, upper part" },
    { name: "newDemand", note: "on the shifted demand curve (the demand curve when it does not shift)" },
    { name: "newSupply", note: "on the shifted supply curve (the supply curve when it does not shift)" },
    { name: "priceAxis", note: "the vertical price axis" },
    { name: "quantityAxis", note: "the horizontal quantity axis" },
    { name: "gap", note: "the middle of the shortage or surplus a price control makes (the equilibrium without one)" },
    { name: "priceControl", note: "on the price ceiling or floor line (the equilibrium without one)" },
    { name: "consumerSurplus", note: "inside the consumer surplus area, between demand and the price" },
    { name: "producerSurplus", note: "inside the producer surplus area, between the price and supply" },
    { name: "deadweightLoss", note: "inside the deadweight loss triangle a price control makes (the equilibrium without one)" },
  ],
  params: [
    { name: "shift", note: "{demand: 'right'|'left', supply: 'right'|'left'}; draws D2/S2 and moves to the new equilibrium. 'increase' = right, 'decrease' = left" },
    { name: "ceiling", note: "a legal maximum price below equilibrium: true, or a price on the 0-11 axis where equilibrium is 5; shows the shortage", range: [0.5, 10.5] },
    { name: "floor", note: "a legal minimum price above equilibrium: true, or a price on the 0-11 axis; shows the surplus", range: [0.5, 10.5] },
    { name: "surplus", note: "true shades consumer surplus (CS), producer surplus (PS) and any deadweight loss (DWL)", default: "false" },
    { name: "good", note: "what is traded, for the quantity axis: 'eggs' gives 'Quantity of eggs'" },
  ],
  facts: "Demand slopes down (law of demand), supply slopes up. Equilibrium is where they cross. Demand right: P and Q rise; demand left: both fall. Supply right: P falls, Q rises; supply left: P rises, Q falls. A ceiling below P* makes a shortage (Qd > Qs); a floor above P* makes a surplus (Qs > Qd); a ceiling above P* or a floor below it does nothing.",
  example: "const m = kit.supplyDemand({shift: {demand: 'right'}, good: 'eggs'}); kit.leader('more buyers: price and quantity rise', m + '.newEquilibrium')",
};

/** Price axis top and quantity axis end, in the graph's own units. */
const TOP = 11;
/** How far one shift moves a curve along the quantity axis. */
const STEP = 2;
/** Demand P = DA - SLOPE (Q - shift); supply P = SA + SLOPE (Q - shift). Unshifted, they cross at (5, 5). */
const [DA, SA, SLOPE] = [9, 1, 0.8];
const LOW = 0.5;
const HIGH = 10.6;

/** A straight curve: price at a quantity, quantity at a price. */
export interface Curve { kind: "demand" | "supply"; shift: number; p(q: number): number; q(p: number): number }
export function curve(kind: "demand" | "supply", shift = 0): Curve {
  return kind === "demand"
    ? { kind, shift, p: (q) => DA - SLOPE * (q - shift), q: (p) => shift + (DA - p) / SLOPE }
    : { kind, shift, p: (q) => SA + SLOPE * (q - shift), q: (p) => shift + (p - SA) / SLOPE };
}
/** Where a demand and a supply curve cross: [Q, P]. */
export function cross(d: Curve, s: Curve): Pt {
  const q = (DA - SA + SLOPE * (d.shift + s.shift)) / (2 * SLOPE);
  return [q, d.p(q)];
}
/** The ends of a curve's drawn stretch, kept inside the frame. */
function stretch(k: Curve): [Pt, Pt] {
  // Demand runs from the top price down to the low one, supply from the low price up; both stay on the axes.
  const [a, b] = k.kind === "demand"
    ? [Math.max(0, k.q(HIGH)), Math.min(TOP - 0.4, k.q(LOW))]
    : [Math.max(0, k.q(LOW)), Math.min(TOP - 0.4, k.q(HIGH))];
  return [[a, k.p(a)], [b, k.p(b)]];
}

type Way = -1 | 0 | 1;
const WAYS: Record<string, Way> = { right: 1, increase: 1, rise: 1, more: 1, out: 1, left: -1, decrease: -1, fall: -1, less: -1, in: -1 };

/** One curve's shift direction from what the model wrote; "up" and "down" mean what they do in textbooks. */
function way(v: unknown, kind: "demand" | "supply"): Way {
  if (v === undefined || v === null || v === false || v === "none") return 0;
  if (typeof v === "string") {
    const w = v.trim().toLowerCase();
    if (w in WAYS) return WAYS[w];
    // A demand curve shifting up is more demand; a supply curve shifting up is less supply (dearer to make).
    if (w === "up") return kind === "demand" ? 1 : -1;
    if (w === "down") return kind === "demand" ? -1 : 1;
  }
  throw new Error(`shift.${kind} must be 'right' (more ${kind}) or 'left' (less ${kind}), not ${JSON.stringify(v)}`);
}

/** The shift from `{demand, supply}` or a phrase like "demand right" or "supply decrease". */
export function readShift(v: unknown): { demand: Way; supply: Way } {
  if (v === undefined || v === null || v === false) return { demand: 0, supply: 0 };
  if (typeof v === "string") {
    const m = /^\s*(demand|supply)\s+(\w+)\s*$/i.exec(v);
    if (!m) throw new Error(`shift must be {demand: 'right'|'left', supply: 'right'|'left'} or a phrase like 'demand right', not "${v}"`);
    const kind = m[1].toLowerCase() as "demand" | "supply";
    return { demand: 0, supply: 0, [kind]: way(m[2], kind) };
  }
  if (typeof v !== "object" || Array.isArray(v)) throw new Error("shift must be {demand: 'right'|'left', supply: 'right'|'left'}");
  const o = v as Record<string, unknown>;
  for (const k of Object.keys(o)) {
    if (k !== "demand" && k !== "supply") throw new Error(`shift has no "${k}": it takes demand and supply, each 'right' or 'left'`);
  }
  return { demand: way(o.demand, "demand"), supply: way(o.supply, "supply") };
}

/** Everything the diagram shows, in graph units: the curves, both equilibria, any control and what is traded. */
export interface Market {
  d1: Curve; s1: Curve; d2: Curve; s2: Curve; shifted: boolean;
  eq1: Pt; eq2: Pt;
  control: null | { kind: "ceiling" | "floor"; price: number; qd: number; qs: number };
  /** The quantity sold and its price: the equilibrium, or the short side of a controlled market. */
  traded: Pt;
}

/** Works the market out. Throws when a ceiling is not below the equilibrium price or a floor not above it. */
export function market(shift: { demand: Way; supply: Way }, ceiling?: number, floor?: number): Market {
  const [d1, s1] = [curve("demand"), curve("supply")];
  const [d2, s2] = [curve("demand", shift.demand * STEP), curve("supply", shift.supply * STEP)];
  const [eq1, eq2] = [cross(d1, s1), cross(d2, s2)];
  const pe = eq2[1];
  const fmt = (v: number): string => String(Math.round(v * 10) / 10);
  let control: Market["control"] = null;
  if (ceiling !== undefined) {
    if (ceiling >= pe - 0.05) {
      throw new Error(`a price ceiling at ${fmt(ceiling)} is not below the equilibrium price ${fmt(pe)}, so it changes nothing (the market already clears under it): pass ceiling below ${fmt(pe)}, like ceiling: ${fmt(pe - 1.6)}, or leave it out`);
    }
    const price = Math.max(Math.max(LOW, d2.p(TOP - 0.4)) + 0.2, ceiling);
    control = { kind: "ceiling", price, qd: Math.min(TOP - 0.4, d2.q(price)), qs: Math.max(0, s2.q(price)) };
  } else if (floor !== undefined) {
    if (floor <= pe + 0.05) {
      throw new Error(`a price floor at ${fmt(floor)} is not above the equilibrium price ${fmt(pe)}, so it changes nothing (the market already clears over it): pass floor above ${fmt(pe)}, like floor: ${fmt(pe + 1.6)}, or leave it out`);
    }
    const price = Math.min(Math.min(HIGH, d2.p(0), s2.p(TOP - 0.4)) - 0.2, floor);
    control = { kind: "floor", price, qd: Math.max(0, d2.q(price)), qs: Math.min(TOP - 0.4, s2.q(price)) };
  }
  const traded: Pt = control ? [Math.min(control.qd, control.qs), control.price] : eq2;
  return { d1, s1, d2, s2, shifted: shift.demand !== 0 || shift.supply !== 0, eq1, eq2, control, traded };
}

/** The welfare areas in graph units: consumer and producer surplus at the traded quantity, and the lost triangle. */
export function welfare(m: Market): { cs: Pt[]; ps: Pt[]; dwl: Pt[] | null } {
  const { d2: d, s2: s, eq2 } = m;
  const [qt, pt] = m.traded;
  // Buyers who get the good pay pt; the most they would pay is on demand. Sellers get pt; their cost is on supply.
  const cs: Pt[] = [[0, d.p(0)], [qt, d.p(qt)], [qt, pt], [0, pt]];
  const q0 = Math.max(0, s.q(0));
  const ps: Pt[] = [[0, pt], [qt, pt], [qt, s.p(qt)]];
  if (s.p(0) >= 0) ps.push([0, s.p(0)]);
  else ps.push([q0, 0], [0, 0]);
  const dwl: Pt[] | null = m.control && eq2[0] - qt > 0.05 ? [[qt, d.p(qt)], eq2, [qt, s.p(qt)]] : null;
  return { cs, ps, dwl };
}

const OWN = ["shift", "ceiling", "floor", "surplus", "good"];

export function supplyDemand(kit: Kit, raw?: unknown): string {
  const o = options(raw, "kit.supplyDemand", OWN, "{shift: {demand: 'right'}}");
  const place = o as Place;
  const shift = readShift(o.shift);
  if (o.ceiling !== undefined && o.floor !== undefined) throw new Error("pass a ceiling or a floor, not both: a market has one price control at a time");
  const level = (v: unknown, name: string, dflt: number): number | undefined =>
    v === undefined || v === false || v === null ? undefined : v === true ? dflt : num(v, name, 0.5, 10.5, dflt);
  const pe = cross(curve("demand", shift.demand * STEP), curve("supply", shift.supply * STEP))[1];
  const m = market(shift, level(o.ceiling, "ceiling", pe - 1.6), level(o.floor, "floor", pe + 1.6));
  const surplus = flag(o.surplus, "surplus", false);
  const good = o.good === undefined ? "" : str(o.good, "good", "eggs", 24);
  const blue = COLORS.blue;
  const copper = COLORS.copper;
  const ctl = COLORS.purple;
  const gapColor = COLORS.red;

  return kit.add("supplyDemand", [raw], place, 3, (r) => {
    const probe = (s: string, size: number): number => kit.text(kit.measure, s, 0, 0, { size, weight: 700 }).rect.w;
    const fsGuess = Math.round(Math.min(26, Math.max(18, Math.min(r.w, r.h) / 20)));
    const ctlName = m.control ? (m.control.kind === "ceiling" ? "price ceiling" : "price floor") : "";
    const right = Math.max(probe("D_2", fsGuess + 2) + 16, m.control ? probe(ctlName, fsGuess) + 18 : 0);
    const f = frame(kit, r, { xMax: TOP, yMax: TOP, xName: good ? `Quantity of ${good}` : "Quantity", yName: "Price", aspect: 1.12, right });
    const { X, Y, fs, box } = f;
    const at = ([q, p]: Pt): Pt => [X(q), Y(p)];
    const seg = (k: Curve): Pt[] => stretch(k).map(at);

    // Curve names at the curves' far ends: demand at its low end, supply at its high end.
    const sub = m.shifted;
    const nameAt = (k: Curve, text: string, color: string): TextBox => {
      const [x, y] = at(stretch(k)[1]);
      return kit.text(kit.measure, text, x + 10, k.kind === "demand" ? y - fs * 0.55 : y, { size: fs + 2, weight: 700, color, align: "left" });
    };
    const curveNames: TextBox[] = [];
    curveNames.push(nameAt(m.d1, sub && m.d2.shift !== 0 ? "D_1" : "D", blue));
    curveNames.push(nameAt(m.s1, sub && m.s2.shift !== 0 ? "S_1" : "S", copper));
    if (m.d2.shift !== 0) curveNames.push(nameAt(m.d2, "D_2", blue));
    if (m.s2.shift !== 0) curveNames.push(nameAt(m.s2, "S_2", copper));
    const ctlText = m.control ? kit.text(kit.measure, ctlName, box.x + box.w + 10, Y(m.control.price), { size: fs, weight: 700, color: ctl, align: "left" }) : null;
    settle(ctlText ? [ctlText, ...curveNames] : curveNames, f.names);

    // Ticks: the equilibrium price and quantity, before and after; a control's quantities.
    const same = (a: number, b: number): boolean => Math.abs(a - b) < 0.05;
    const pTicks = sub
      ? (same(m.eq1[1], m.eq2[1]) ? [{ v: m.eq1[1], text: "P_1 = P_2", rank: 0 }] : [{ v: m.eq1[1], text: "P_1", rank: 1 }, { v: m.eq2[1], text: "P_2", rank: 0 }])
      : [{ v: m.eq1[1], text: "P*", rank: 0 }];
    const qTicks = sub
      ? (same(m.eq1[0], m.eq2[0]) ? [{ v: m.eq1[0], text: "Q_1 = Q_2", rank: 2 }] : [{ v: m.eq1[0], text: "Q_1", rank: 3 }, { v: m.eq2[0], text: "Q_2", rank: 2 }])
      : [{ v: m.eq1[0], text: "Q*", rank: 2 }];
    if (m.control) {
      qTicks.push({ v: m.control.qs, text: "Q_s", rank: 0 }, { v: m.control.qd, text: "Q_d", rank: 1 });
      pTicks.push({ v: m.control.price, text: m.control.kind === "ceiling" ? "P_c" : "P_f", rank: 1 });
    }
    const tickTexts = [...ticks(kit, f, "y", pTicks), ...ticks(kit, f, "x", qTicks)];

    // The gap a control makes, marked on its line, named on the open side (below a ceiling, above a floor).
    let gapText: TextBox | null = null;
    let gapMid: Pt = at(m.eq2);
    if (m.control) {
      const { qd, qs, price, kind } = m.control;
      gapMid = at([(qd + qs) / 2, price]);
      const dy = (kind === "ceiling" ? 1 : -1) * fs * 1.05;
      gapText = kit.text(kit.measure, kind === "ceiling" ? "shortage" : "surplus", gapMid[0], gapMid[1] + dy, { size: fs, weight: 700, color: gapColor });
    }

    // Surplus shading and its short names where they fit.
    const w = welfare(m);
    const areas = { cs: w.cs.map(at), ps: w.ps.map(at), dwl: w.dwl ? w.dwl.map(at) : null };
    const areaNames: TextBox[] = [];
    if (surplus) {
      const small = Math.max(16, fs - 4);
      const put = (s: string, pts: Pt[], color: string): void => {
        const [cx, cy] = middle(pts);
        const t = kit.text(kit.measure, s, cx, cy, { size: small, weight: 700, color, on: tint(color, 0.72) });
        if (fitsIn(t, pts)) areaNames.push(t);
      };
      put("CS", areas.cs, blue);
      put("PS", areas.ps, copper);
      if (areas.dwl) put("DWL", areas.dwl, COLORS.ink);
    }

    // Shift arrows: demand moved at a high price, supply at a low one, each from the old curve to the new.
    const arrows: Pt[][] = [];
    const across = (a: Curve, b: Curve, price: number): void => {
      const [xa, xb] = [X(a.q(price)), X(b.q(price))];
      const s = Math.sign(xb - xa);
      arrows.push([[xa + s * 8, Y(price)], [xb - s * 8, Y(price)]]);
    };
    if (m.d2.shift !== 0) across(m.d1, m.d2, 7.2);
    if (m.s2.shift !== 0) across(m.s1, m.s2, 2.8);
    const [e1, e2] = [at(m.eq1), at(m.eq2)];
    const move = Math.hypot(e2[0] - e1[0], e2[1] - e1[1]);
    const moveLine: Pt[] | null = move > 24 ? [
      [e1[0] + ((e2[0] - e1[0]) / move) * 11, e1[1] + ((e2[1] - e1[1]) / move) * 11],
      [e2[0] - ((e2[0] - e1[0]) / move) * 11, e2[1] - ((e2[1] - e1[1]) / move) * 11],
    ] : null;

    const texts = [...f.names, ...tickTexts, ...curveNames, ...(ctlText ? [ctlText] : []), ...(gapText ? [gapText] : []), ...areaNames];
    const on = (k: Curve, q: number): Pt => at([q, k.p(q)]);
    const anchors: Record<string, Pt> = {
      equilibrium: e1,
      newEquilibrium: e2,
      demand: on(m.d1, 2),
      supply: on(m.s1, 8),
      newDemand: on(m.d2, Math.max(0.5, 2 + m.d2.shift)),
      newSupply: on(m.s2, Math.min(9.5, 8 + m.s2.shift)),
      priceAxis: [box.x, Y(TOP * 0.62)],
      quantityAxis: [X(TOP * 0.62), box.y + box.h],
      gap: gapMid,
      priceControl: m.control ? at([Math.min(m.control.qd, m.control.qs) * 0.45, m.control.price]) : e2,
      consumerSurplus: middle(areas.cs),
      producerSurplus: middle(areas.ps),
      deadweightLoss: areas.dwl ? middle(areas.dwl) : e2,
    };
    // Every line drawn, so notes may sit in the graph's empty space without covering one.
    const strokes: Pt[][] = [...axisStrokes(f), seg(m.d1), seg(m.s1), [[box.x, e1[1]], e1, [e1[0], box.y + box.h]], ...arrows];
    if (m.d2.shift !== 0) strokes.push(seg(m.d2));
    if (m.s2.shift !== 0) strokes.push(seg(m.s2));
    if (m.shifted) strokes.push([[box.x, e2[1]], e2, [e2[0], box.y + box.h]]);
    if (moveLine) strokes.push(moveLine);
    if (m.control) {
      const y = Y(m.control.price);
      strokes.push([[box.x, y], [box.x + box.w, y]], ...[m.control.qd, m.control.qs].map((q): Pt[] => [[X(q), y], [X(q), box.y + box.h]]));
    }

    return {
      bounds: union([box, ...texts.map((t) => t.rect)]), texts, anchors, strokes,
      draw: (c, p) => {
        const axes = stage(p, 0, 0.12);
        drawAxes(c, f, axes);
        for (const t of f.names) drawLabel(c, t, axes);
        // Shading first, under the lines.
        const shade = surplus ? stage(p, 0.82, 1) : 0;
        area(c, areas.cs, tint(blue, 0.7), shade);
        area(c, areas.ps, tint(copper, 0.7), shade);
        if (areas.dwl) area(c, areas.dwl, tint(COLORS.grey, 0.55), shade);
        // The first curves; faded once they have been replaced.
        const first = stage(p, 0.08, 0.45);
        const later = stage(p, 0.5, 0.75);
        const fade = (shifts: boolean, color: string): string => (shifts && later > 0 ? tint(color, 0.45 * later) : color);
        line(c, partial(seg(m.d1), first), fade(m.d2.shift !== 0, blue), 4);
        line(c, partial(seg(m.s1), first), fade(m.s2.shift !== 0, copper), 4);
        const eqIn = stage(p, 0.42, 0.55);
        // Dashed guides from each equilibrium to both axes.
        const guide = (e: Pt, alpha: number, color: string): void => {
          if (alpha <= 0) return;
          c.save();
          c.globalAlpha = alpha;
          dashed(c, [[box.x, e[1]], e, [e[0], box.y + box.h]], color);
          c.restore();
        };
        guide(e1, eqIn, m.shifted ? COLORS.grey : COLORS.ink);
        if (m.d2.shift !== 0) line(c, partial(seg(m.d2), later), blue, 4);
        if (m.s2.shift !== 0) line(c, partial(seg(m.s2), later), copper, 4);
        if (m.shifted) guide(e2, stage(p, 0.7, 0.82), COLORS.ink);
        for (const a of arrows) {
          if (later > 0) arrowLine(c, partial(a, later), COLORS.gold, 3.5, 13);
        }
        if (eqIn > 0) dot(c, e1, m.shifted ? COLORS.grey : COLORS.ink, 7 * eqIn, m.shifted && later > 0);
        if (moveLine && stage(p, 0.74, 0.88) > 0) arrowLine(c, partial(moveLine, stage(p, 0.74, 0.88)), COLORS.ink, 3, 11);
        if (m.shifted && stage(p, 0.74, 0.88) > 0) dot(c, e2, COLORS.ink, 7 * stage(p, 0.74, 0.88));
        // The price control: its line across, the gap on it and the quantities each side wants.
        if (m.control) {
          const k = stage(p, 0.7, 0.95);
          const { price, qd, qs } = m.control;
          const y = Y(price);
          line(c, partial([[box.x, y], [box.x + box.w, y]], k), ctl, 3);
          if (k > 0) {
            c.save();
            c.globalAlpha = k;
            for (const q of [qd, qs]) dashed(c, [[X(q), y], [X(q), box.y + box.h]], COLORS.grey);
            const [xa, xb] = [X(Math.min(qd, qs)), X(Math.max(qd, qs))];
            line(c, [[xa, y], [xb, y]], gapColor, 7);
            for (const x of [xa, xb]) line(c, [[x, y - 11], [x, y + 11]], gapColor, 3);
            c.restore();
            for (const q of [qd, qs]) dot(c, at([q, price]), COLORS.ink, 5 * k);
          }
          if (gapText) { knockout(c, gapText, k); drawLabel(c, gapText, k); }
          if (ctlText) drawLabel(c, ctlText, k);
        }
        const named = stage(p, 0.3, 0.55);
        for (const t of curveNames) {
          const late = (t.text === "D_2" || t.text === "S_2") ? later : named;
          drawLabel(c, t, late);
        }
        for (const t of tickTexts) drawLabel(c, t, eqIn);
        for (const t of areaNames) drawLabel(c, t, shade);
      },
    };
  }, "full");
}

export const asset: Asset2d = {
  card,
  build: supplyDemand,
  gallery: [
    "kit.supplyDemand({ceiling: true, surplus: true, good: 'rental flats'})",
    "kit.supplyDemand({floor: 7, good: 'labour'}); kit.title('A minimum wage above market')",
    "kit.supplyDemand({shift: {demand: 'left', supply: 'left'}, surplus: true})",
    "kit.supplyDemand({shift: 'supply left', slot: 'left'}); kit.supplyDemand({shift: 'supply right', slot: 'right'})",
    "const m = kit.supplyDemand({shift: {supply: 'left'}, good: 'eggs'}); kit.title('Why eggs got dearer'); kit.leader('bird flu cuts supply', m + '.newSupply'); kit.leader('higher price, fewer eggs', m + '.newEquilibrium'); kit.leader('before', m + '.equilibrium'); kit.caption('Less supply: price up, quantity down.')",
  ],
};
