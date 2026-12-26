import { describe, expect, it } from "vitest";
import { Kit, type Pt } from "../../../kit";
import { circularFlow } from "./circular-flow";
import { atc, avc, costCurves, lowest, mc, supplyAt } from "./cost-curves";
import { POINTS, frontierY, ppf, where } from "./ppf";
import { cross, curve, market, readShift, supplyDemand, welfare } from "./supply-demand";

const measure = (text: string, font: string): number => text.length * Number(/(\d+(?:\.\d+)?)px/.exec(font)?.[1] ?? 16) * 0.55;

/** The anchors of the part `id` on `kit`. */
function anchorsOf(kit: Kit, id: string): Record<string, Pt> {
  const item = kit.mark().items.find((i) => i.id === id);
  return item?.built?.anchors ?? {};
}

describe("supply and demand", () => {
  it("puts the equilibrium at the true crossing of the drawn curves", () => {
    for (const [ds, ss] of [[0, 0], [2, 0], [-2, 0], [0, 2], [0, -2], [2, 2], [-2, 2]]) {
      const [d, s] = [curve("demand", ds), curve("supply", ss)];
      const [q, p] = cross(d, s);
      expect(d.p(q)).toBeCloseTo(p, 9);
      expect(s.p(q)).toBeCloseTo(p, 9);
    }
  });

  it("moves price and quantity the right way for each shift", () => {
    const base = market({ demand: 0, supply: 0 });
    const after = (demand: -1 | 0 | 1, supply: -1 | 0 | 1): Pt => market({ demand, supply }).eq2;
    const [q0, p0] = base.eq1;
    // demand right: P up, Q up; demand left: both down
    expect(after(1, 0)[1]).toBeGreaterThan(p0);
    expect(after(1, 0)[0]).toBeGreaterThan(q0);
    expect(after(-1, 0)[1]).toBeLessThan(p0);
    expect(after(-1, 0)[0]).toBeLessThan(q0);
    // supply right: P down, Q up; supply left: P up, Q down
    expect(after(0, 1)[1]).toBeLessThan(p0);
    expect(after(0, 1)[0]).toBeGreaterThan(q0);
    expect(after(0, -1)[1]).toBeGreaterThan(p0);
    expect(after(0, -1)[0]).toBeLessThan(q0);
    // both right: Q up, P unchanged for equal shifts
    expect(after(1, 1)[0]).toBeGreaterThan(q0);
    expect(after(1, 1)[1]).toBeCloseTo(p0, 9);
  });

  it("reads shifts the way textbooks and models write them", () => {
    expect(readShift({ demand: "right" })).toEqual({ demand: 1, supply: 0 });
    expect(readShift({ supply: "decrease" })).toEqual({ demand: 0, supply: -1 });
    expect(readShift("supply left")).toEqual({ demand: 0, supply: -1 });
    // supply "up" is a decrease in supply (dearer to make); demand "up" is an increase
    expect(readShift({ supply: "up", demand: "up" })).toEqual({ demand: 1, supply: -1 });
    expect(() => readShift({ demand: "sideways" })).toThrow(/'right'.*'left'/);
    expect(() => readShift({ price: "up" })).toThrow(/demand and supply/);
  });

  it("a ceiling below equilibrium makes a shortage, a floor above it a surplus", () => {
    const pe = market({ demand: 0, supply: 0 }).eq1[1];
    const c = market({ demand: 0, supply: 0 }, pe - 1.5).control;
    expect(c?.kind).toBe("ceiling");
    expect(c && c.qd > c.qs).toBe(true);
    const f = market({ demand: 0, supply: 0 }, undefined, pe + 1.5).control;
    expect(f && f.qs > f.qd).toBe(true);
  });

  it("refuses a ceiling above equilibrium or a floor below it, saying why and what to pass", () => {
    expect(() => market({ demand: 0, supply: 0 }, 8)).toThrow(/not below the equilibrium price 5.*changes nothing.*ceiling below 5/);
    expect(() => market({ demand: 0, supply: 0 }, undefined, 3)).toThrow(/not above the equilibrium price 5/);
    const kit = new Kit(measure);
    expect(() => supplyDemand(kit, { ceiling: 9 })).toThrow(Error);
    expect(() => supplyDemand(kit, { ceiling: 3, floor: 7 })).toThrow(/not both/);
  });

  it("measures surplus and deadweight loss from the traded quantity", () => {
    const free = welfare(market({ demand: 0, supply: 0 }));
    expect(free.dwl).toBeNull();
    const capped = welfare(market({ demand: 0, supply: 0 }, 3.4));
    expect(capped.dwl).not.toBeNull();
  });

  it("puts the anchors on the curves and the equilibrium on the crossing", () => {
    const kit = new Kit(measure);
    const id = supplyDemand(kit, { shift: { demand: "right" }, ceiling: 4.4 });
    const a = anchorsOf(kit, id);
    // the drawn crossing: equal board y for both curves at the equilibrium's x
    expect(a.equilibrium[1]).toBeLessThan(a.quantityAxis[1]);
    expect(a.newEquilibrium[0]).toBeGreaterThan(a.equilibrium[0]);
    expect(a.newEquilibrium[1]).toBeLessThan(a.equilibrium[1]); // higher price is higher up
    expect(a.gap[1]).toBeCloseTo(a.priceControl[1], 6);
    expect(kit.check()).toEqual([]);
  });

  it("names unknown options and bad values", () => {
    const kit = new Kit(measure);
    expect(() => supplyDemand(kit, { shfit: { demand: "right" } })).toThrow(/did you mean shift/);
    expect(() => supplyDemand(kit, "demand right")).toThrow(/options object/);
    expect(() => supplyDemand(kit, { ceiling: "low" })).toThrow(/number/);
    // a ceiling far below is clamped onto the graph, not off it
    expect(() => supplyDemand(kit, { ceiling: 0.5 })).not.toThrow();
    expect(kit.check()).toEqual([]);
  });
});

describe("cost curves", () => {
  it("MC cuts AVC and ATC at their minimums", () => {
    const [qv, v] = lowest(avc);
    const [qt, t] = lowest(atc);
    expect(mc(qv)).toBeCloseTo(v, 4);
    expect(mc(qt)).toBeCloseTo(t, 4);
    expect(qv).toBeCloseTo(5, 4);
    expect(qt).toBeGreaterThan(qv); // ATC's minimum is right of AVC's
    expect(lowest(mc)[0]).toBeLessThan(qv); // MC turns up first
  });

  it("the firm produces where MC = P on MC's rising part", () => {
    for (const p of [7, 10, 14, 19]) {
      const q = supplyAt(p);
      expect(mc(q)).toBeCloseTo(p, 6);
      expect(q).toBeGreaterThan(lowest(mc)[0]);
    }
  });

  it("puts minAtc and minAvc anchors on MC", () => {
    const kit = new Kit(measure);
    const a = anchorsOf(kit, costCurves(kit, { price: 14 }));
    expect(a.minAtc[0]).toBeGreaterThan(a.minAvc[0]);
    expect(a.minAtc[1]).toBeLessThan(a.minAvc[1]); // ATC min is higher up
    expect(a.profitMax[1]).toBeLessThan(a.minAtc[1]); // price 14 is above min ATC: profit
    expect(kit.check()).toEqual([]);
  });

  it("refuses a price below the shutdown point and clamps a high one", () => {
    const kit = new Kit(measure);
    expect(() => costCurves(kit, { price: 3 })).toThrow(/shuts down/);
    expect(() => costCurves(kit, { price: 99 })).not.toThrow();
    expect(() => costCurves(kit, { prise: 9 })).toThrow(/did you mean price/);
  });
});

describe("production possibility frontier", () => {
  it("is bowed out: the y good given up for each extra unit of x keeps rising", () => {
    let last = 0;
    for (let x = 0; x < 7; x++) {
      const cost = frontierY(x) - frontierY(x + 1);
      expect(cost).toBeGreaterThan(last);
      last = cost;
    }
  });

  it("puts A and B on the frontier, the inefficient point inside and the unattainable one outside", () => {
    expect(where(POINTS.a)).toBe(0);
    expect(where(POINTS.b)).toBe(0);
    expect(where(POINTS.inside)).toBe(-1);
    expect(where(POINTS.outside)).toBe(1);
    // growth brings the unattainable point within reach
    expect(where(POINTS.outside, 1.25)).toBe(-1);
  });

  it("draws with growth and without points, cleanly", () => {
    for (const o of [{}, { growth: true }, { points: false, cost: false }, { slot: "left" }]) {
      const kit = new Kit(measure);
      const a = anchorsOf(kit, ppf(kit, o));
      expect(a.inefficient[1]).toBeGreaterThan(a.efficient[1]);
      expect(kit.check()).toEqual([]);
    }
    expect(() => ppf(new Kit(measure), { growth: "yes" })).toThrow(/true or false/);
  });
});

describe("circular flow", () => {
  it("runs money and goods in opposite directions round the loop", () => {
    const kit = new Kit(measure);
    const a = anchorsOf(kit, circularFlow(kit));
    // Top: goods go firms -> market -> households (left to right), money the other way.
    expect(a.goodsSold[0]).toBeLessThan(a.productMarket[0]);
    expect(a.goodsBought[0]).toBeGreaterThan(a.productMarket[0]);
    expect(a.spending[0]).toBeGreaterThan(a.productMarket[0]);
    expect(a.revenue[0]).toBeLessThan(a.productMarket[0]);
    // Bottom: factors households -> market -> firms, income from the market to households.
    expect(a.factorsSold[0]).toBeGreaterThan(a.factorMarket[0]);
    expect(a.wages[0]).toBeLessThan(a.factorMarket[0]);
    expect(a.firms[0]).toBeLessThan(a.households[0]);
    expect(kit.check()).toEqual([]);
  });

  it("fits a half slot by using the shorter market name", () => {
    const kit = new Kit(measure);
    circularFlow(kit, { slot: "left-half" });
    expect(kit.check()).toEqual([]);
  });
});
