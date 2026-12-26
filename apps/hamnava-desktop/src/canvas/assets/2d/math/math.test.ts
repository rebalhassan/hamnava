import { describe, expect, it } from "vitest";
import { runChunk } from "../../../chunk";
import { type Kit as KitT, Kit, type Pt } from "../../../kit";
import { assetKitApi } from "../../api";
import { decimalsOf, grain, niceStep, parseHops, parseInequality, plan, tickAnchor, tickLabel, ticks } from "./number-line";
import { exactRatio, ratioText, roles, solveSides } from "./right-triangle";
import { fmt, fraction, parseNumber, segHits, surd } from "./shared";
import { exactTrig, norm, piText, radiansToDegrees } from "./unit-circle";
import { angleOf, magnitude, magnitudeText, readVector, solve } from "./vector";
import { circles, maskAt, regionMask, regionName, shadeRegions, sortItems } from "./venn";

const measure = (text: string, font: string): number => text.length * Number(/(\d+(?:\.\d+)?)px/.exec(font)?.[1] ?? 16) * 0.55;

/** Runs `code` on a fresh kit; returns the kit and the first part's anchors. */
function draw(code: string, kind: string): { kit: KitT; anchors: Record<string, Pt>; hull?: Pt[] } {
  const kit = new Kit(measure);
  const err = runChunk(code, { kit: assetKitApi(kit) });
  expect(err, code).toBeNull();
  const item = kit.mark().items.find((i) => i.kind === kind);
  expect(item?.built, code).toBeDefined();
  return { kit, anchors: item?.built?.anchors ?? {}, hull: item?.built?.hull };
}
const throws = (code: string, msg: RegExp): void => {
  const kit = new Kit(measure);
  expect(runChunk(code, { kit: assetKitApi(kit) }), code).toMatch(msg);
};

describe("shared number text", () => {
  it("reads fractions, mixed numbers and decimals", () => {
    expect(parseNumber("3/4")).toBe(0.75);
    expect(parseNumber("-1 1/2")).toBe(-1.5);
    expect(parseNumber("−2.5")).toBe(-2.5);
    expect(parseNumber("1/0")).toBeNaN();
    expect(parseNumber("abc")).toBeNaN();
  });
  it("writes fractions in lowest terms and surds in simplest form", () => {
    expect(fraction(6, 8)).toBe("3/4");
    expect(fraction(-2, 4)).toBe("−1/2");
    expect(fraction(4, 2)).toBe("2");
    expect(surd(8)).toBe("2√2");
    expect(surd(13)).toBe("√13");
    expect(surd(25)).toBe("5");
    expect(fmt(0.1 + 0.2)).toBe("0.3");
    expect(fmt(-0)).toBe("0");
  });
});

describe("number line", () => {
  it("picks tidy 1-2-5 tick steps", () => {
    expect(niceStep(10, 10)).toBe(1);
    expect(niceStep(1, 10)).toBe(0.1);
    expect(niceStep(30, 10)).toBe(5);
    expect(niceStep(200, 10)).toBe(20);
    expect(ticks(-1, 1, 0.5)).toEqual([-1, -0.5, 0, 0.5, 1]);
    expect(ticks(0, 1, 0.1)).toEqual([0, 0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9, 1]);
  });
  it("keeps whole-number sums on whole-number ticks", () => {
    expect(grain([-3, 2])).toBe(1);
    expect(grain([0.5, 1])).toBe(0.5);
    expect(grain([0.35])).toBe(0.05);
    const p = plan({}, [-3, 2], { left: false, right: false });
    expect(p.step).toBe(1);
    expect(p.from).toBeLessThanOrEqual(-3);
    expect(p.to).toBeGreaterThanOrEqual(2);
  });
  it("labels ticks as fractions, decimals and negatives", () => {
    expect(tickLabel(0.75, 0.25, 4)).toBe("3/4");
    expect(tickLabel(0.5, 0.25, 4)).toBe("1/2");
    expect(tickLabel(1, 0.25, 4)).toBe("1");
    expect(tickLabel(-2, 1)).toBe("−2");
    expect(tickLabel(0.3, 0.1)).toBe("0.3");
    expect(decimalsOf(0.25)).toBe(2);
    expect(tickAnchor(-2)).toBe("n-2");
    expect(tickAnchor(2.5)).toBe("n2_5");
    expect(tickAnchor(0.1 * 3)).toBe("n0_3");
  });
  it("reads inequalities with the right open and closed ends", () => {
    expect(parseInequality("x >= 2")).toMatchObject([{ lo: 2, hi: Infinity, loClosed: true }]);
    expect(parseInequality("x > 3")).toMatchObject([{ lo: 3, hi: Infinity, loClosed: false }]);
    expect(parseInequality("x ≤ -1")).toMatchObject([{ lo: -Infinity, hi: -1, hiClosed: true }]);
    expect(parseInequality("-1 < x <= 3")).toMatchObject([{ lo: -1, hi: 3, loClosed: false, hiClosed: true }]);
    // Written the other way round: 3 > x means x < 3.
    expect(parseInequality("3 > x")).toMatchObject([{ lo: -Infinity, hi: 3, hiClosed: false }]);
    expect(parseInequality("5 >= x > 1")).toMatchObject([{ lo: 1, hi: 5, loClosed: false, hiClosed: true }]);
    const two = parseInequality("x < 0 or x >= 4");
    expect(two).toHaveLength(2);
    expect(two[1]).toMatchObject({ lo: 4, loClosed: true });
    expect(parseInequality("x > -1 and x < 3")).toMatchObject([{ lo: -1, hi: 3 }]);
    expect(parseInequality("x > 1/2")[0].lo).toBe(0.5);
    expect(parseInequality("-1 < x <= 3")[0].text).toBe("−1 < x ≤ 3");
    expect(() => parseInequality("3 < x < 1")).toThrow(/no number fits/);
    expect(() => parseInequality("x is big")).toThrow(/x >= 2/);
  });
  it("does sums hop by hop", () => {
    const a = parseHops("-3 + 5");
    expect(a?.start).toBe(-3);
    expect(a?.hops).toEqual([{ from: -3, to: 2, text: "+5" }]);
    const b = parseHops("2 - 7 + (-1)");
    expect(b?.hops.map((h) => h.to)).toEqual([-5, -6]);
    expect(parseHops("0.1 + 0.2")?.hops[0].to).toBe(0.3);
    expect(parseHops("4 - (-2)")?.hops[0].to).toBe(6);
    expect(() => parseHops("5")).toThrow(/at least one/);
    expect(() => parseHops("3 + 0")).toThrow(/goes nowhere/);
  });
  it("puts anchors on the line at the right numbers, and ends on the shading", () => {
    const { anchors } = draw("kit.numberLine({shade: '-1 < x <= 3'})", "numberLine");
    expect(anchors.low[0]).toBeCloseTo(anchors["n-1"][0]);
    expect(anchors.high[0]).toBeCloseTo(anchors.n3[0]);
    expect(anchors.low[1]).toBe(anchors.n0[1]);
    expect(anchors.n1[0] - anchors.n0[0]).toBeCloseTo(anchors.n2[0] - anchors.n1[0]);
    const hop = draw("kit.numberLine({hops: '-3 + 5'})", "numberLine").anchors;
    expect(hop.begin[0]).toBeCloseTo(hop["n-3"][0]);
    expect(hop.result[0]).toBeCloseTo(hop.n2[0]);
    expect(hop.hop1[1]).toBeLessThan(hop.n0[1]);
  });
  it("explains bad input", () => {
    throws("kit.numberLine({from: 0, to: 5, points: [9]})", /off the line/);
    throws("kit.numberLine({from: 0, to: 1000, step: 0.1})", /bigger step/);
    throws("kit.numberLine({shades: 'x > 2'})", /did you mean shade/);
    throws("kit.numberLine({from: 5, to: 1})", /from < to/);
  });
});

describe("vector", () => {
  it("adds, subtracts and scales correctly", () => {
    const add = solve(readVector({ a: [3, 2], b: [1, -3] }));
    expect(add.result).toEqual([4, -1]);
    // Head to tail: b starts at a's tip, the resultant ends at b's tip.
    expect(add.arrows.find((a) => a.role === "b")?.from).toEqual([3, 2]);
    expect(add.arrows.find((a) => a.role === "result")?.to).toEqual([4, -1]);
    const par = solve(readVector({ a: [3, 1], b: [1, 2], op: "parallelogram" }));
    expect(par.result).toEqual([4, 3]);
    const sub = solve(readVector({ a: [4, 2], b: [1, 3], op: "subtract" }));
    expect(sub.result).toEqual([3, -1]);
    // a − b runs from b's tip to a's tip.
    expect(sub.arrows.find((a) => a.role === "result")).toMatchObject({ from: [1, 3], to: [4, 2] });
    const sc = solve(readVector({ a: [2, -1], op: "scale", k: -1.5 }));
    expect(sc.result).toEqual([-3, 1.5]);
    expect(solve(readVector({ a: [0.1, 0.2], b: [0.2, 0.1] })).result).toEqual([0.3, 0.3]);
  });
  it("measures size and direction", () => {
    expect(magnitude([3, 4])).toBe(5);
    expect(magnitudeText([3, 4])).toBe("5");
    expect(magnitudeText([3, 2])).toBe("√13 ≈ 3.61");
    expect(magnitudeText([2, 2])).toBe("2√2 ≈ 2.83");
    expect(angleOf([1, 0])).toBe(0);
    expect(angleOf([0, 1])).toBe(90);
    expect(angleOf([-1, 0])).toBe(180);
    expect(angleOf([0, -1])).toBe(270);
    expect(angleOf([1, -1])).toBe(315);
    expect(angleOf([4, 3])).toBeCloseTo(36.87, 2);
  });
  it("defaults components and angle on for one vector only, and clamps k", () => {
    expect(readVector({ a: [3, 2] })).toMatchObject({ op: "single", components: true, angle: true });
    expect(readVector({ a: [3, 2], b: [1, 1] })).toMatchObject({ op: "add", components: false, angle: false });
    expect(readVector({ a: [1, 1], k: 20 }).k).toBe(5);
    expect(readVector({ a: [1, 1], k: 20 }).notes[0]).toMatch(/clamped/);
  });
  it("puts anchors at the vector's ends and on its components", () => {
    const { anchors } = draw("kit.vector({a: [3, 2], b: [1, -3], components: true})", "vector");
    // Grid units: one step right is the same length as one step up.
    const unitX = (anchors.head[0] - anchors.tail[0]) / 3;
    const unitY = (anchors.tail[1] - anchors.head[1]) / 2;
    expect(unitX).toBeCloseTo(unitY);
    expect(anchors.tail).toEqual(anchors.origin);
    expect(anchors.xComponent[1]).toBeCloseTo(anchors.tail[1]);
    expect(anchors.yComponent[0]).toBeCloseTo(anchors.head[0]);
    expect(anchors.resultantHead[0]).toBeCloseTo(anchors.tail[0] + 4 * unitX);
    expect(anchors.resultantHead[1]).toBeCloseTo(anchors.tail[1] + 1 * unitY);
    expect(anchors.bHead).toEqual(anchors.resultantHead);
  });
  it("explains bad input", () => {
    throws("kit.vector({a: [0, 0]})", /zero vector/);
    throws("kit.vector({a: [3, 2], op: 'add'})", /needs b/);
    throws("kit.vector({a: 3})", /\[x, y\]/);
    throws("kit.vector({a: [1, 1], op: 'cross'})", /not one of/);
    throws("kit.vector({a: [1, 1], k: 0})", /zero vector/);
  });
});

describe("right triangle", () => {
  it("names sides relative to θ, swapping when θ moves", () => {
    expect(roles("A")).toEqual({ opposite: "BC", adjacent: "AC", hypotenuse: "AB" });
    expect(roles("B")).toEqual({ opposite: "AC", adjacent: "BC", hypotenuse: "AB" });
    const atA = draw("kit.rightTriangle({opposite: 3, adjacent: 4})", "rightTriangle").anchors;
    const atB = draw("kit.rightTriangle({opposite: 3, adjacent: 4, theta: 'B'})", "rightTriangle").anchors;
    // θ at A: opposite is the vertical side BC, adjacent the bottom AC.
    expect(atA.opposite[0]).toBeCloseTo(atA.C[0]);
    expect(atA.adjacent[1]).toBeCloseTo(atA.C[1]);
    // θ at B: opposite is now the bottom, adjacent the vertical side.
    expect(atB.opposite[1]).toBeCloseTo(atB.C[1]);
    expect(atB.adjacent[0]).toBeCloseTo(atB.C[0]);
    // θ sits at its corner, inside the triangle.
    expect(Math.hypot(atA.theta[0] - atA.A[0], atA.theta[1] - atA.A[1])).toBeLessThan(Math.hypot(atA.theta[0] - atA.B[0], atA.theta[1] - atA.B[1]));
    expect(Math.hypot(atB.theta[0] - atB.B[0], atB.theta[1] - atB.B[1])).toBeLessThan(Math.hypot(atB.theta[0] - atB.A[0], atB.theta[1] - atB.A[1]));
  });
  it("draws true proportions", () => {
    for (const [o, a] of [[3, 4], [5, 12], [1, 2]]) {
      const { anchors } = draw(`kit.rightTriangle({opposite: ${o}, adjacent: ${a}})`, "rightTriangle");
      const bc = Math.abs(anchors.C[1] - anchors.B[1]);
      const ac = Math.abs(anchors.C[0] - anchors.A[0]);
      expect(bc / ac).toBeCloseTo(o / a, 6);
      expect(anchors.B[0]).toBeCloseTo(anchors.C[0]);
    }
  });
  it("keeps every side's name off all three sides, at either θ and in any slot", () => {
    for (const code of [
      "kit.rightTriangle({opposite: 3, adjacent: 4})", "kit.rightTriangle({opposite: 3, adjacent: 4, theta: 'B'})",
      "kit.rightTriangle({opposite: 1, adjacent: 5})", "kit.rightTriangle({opposite: 5, adjacent: 1, theta: 'B'})",
      "kit.rightTriangle({slot: 'top-left'})", "kit.rightTriangle({hypotenuse: 13, adjacent: 12, slot: 'right'})",
    ]) {
      const kit = new Kit(measure);
      expect(runChunk(code, { kit: assetKitApi(kit) })).toBeNull();
      const built = kit.mark().items[0].built;
      const { A, B, C } = built?.anchors ?? {};
      const names = (built?.texts ?? []).filter((t) => ["hypotenuse", "opposite", "adjacent"].includes(t.text) || /^\d/.test(t.text) || t.text.startsWith("√"));
      expect(names.length, code).toBeGreaterThanOrEqual(3);
      for (const t of names) for (const [p0, p1] of [[A, B], [B, C], [C, A]]) expect(segHits(p0, p1, t.rect, 4), `${code}: ${t.text}`).toBe(false);
    }
  });

  it("checks Pythagoras and works out the missing side", () => {
    expect(solveSides({ opposite: 3, adjacent: 4 })).toEqual({ opposite: 3, adjacent: 4, hypotenuse: 5 });
    expect(solveSides({ hypotenuse: 13, adjacent: 12 }).opposite).toBeCloseTo(5);
    expect(solveSides({ opposite: 3, adjacent: 4, hypotenuse: 5 }).hypotenuse).toBe(5);
    expect(() => solveSides({ opposite: 3, adjacent: 4, hypotenuse: 6 })).toThrow(/not a right triangle.*would be 5/);
    expect(() => solveSides({ opposite: 5, hypotenuse: 4 })).toThrow(/longer/);
    const t = solveSides({ hypotenuse: 2, degrees: 30 });
    expect(t.opposite).toBeCloseTo(1);
    expect(t.adjacent).toBeCloseTo(Math.sqrt(3));
    expect(() => solveSides({ opposite: 3, adjacent: 4, degrees: 60 })).toThrow(/not 60/);
  });
  it("writes the ratios exactly", () => {
    expect(ratioText(3, 5)).toBe("= 3/5 = 0.6");
    expect(ratioText(1, 1)).toBe("= 1");
    expect(ratioText(5, 13)).toBe("= 5/13 ≈ 0.385");
    expect(exactRatio(Math.sqrt(3), 2)).toBe("√3/2");
    expect(exactRatio(1, Math.sqrt(3))).toBe("√3/3");
    expect(exactRatio(1, Math.sqrt(2))).toBe("√2/2");
    expect(exactRatio(Math.sqrt(3), 1)).toBe("√3");
    expect(ratioText(0.4, 0.95)).toBe("≈ 0.421");
  });
  it("explains bad input", () => {
    throws("kit.rightTriangle({opposite: 3, adjacent: 4, hypotenuse: 6})", /not a right triangle/);
    throws("kit.rightTriangle({degrees: 120})", /between 0° and 90°/);
    throws("kit.rightTriangle({theta: 'C'})", /'A'.*'B'/);
    throws("kit.rightTriangle({opposite: 1, adjacent: 50})", /too thin/);
    throws("kit.rightTriangle({oposite: 3})", /did you mean opposite/);
  });
});

describe("venn", () => {
  it("names and finds regions", () => {
    expect(regionName(0, 2)).toBe("outside");
    expect(regionName(1, 2)).toBe("onlyA");
    expect(regionName(3, 2)).toBe("AB");
    expect(regionName(5, 3)).toBe("AC");
    expect(regionName(7, 3)).toBe("ABC");
    expect(regionMask("BC", 3)).toBe(6);
    expect(regionMask("onlyC", 3)).toBe(4);
    expect(regionMask("CB", 3)).toBeNull();
  });
  it("sorts items into the region their sets put them in", () => {
    const r = sortItems([[2, 4, 6, 8].map(String), [3, 6, 9].map(String)], ["1", "5"]);
    expect(r.get(1)).toEqual(["2", "4", "8"]);
    expect(r.get(3)).toEqual(["6"]);
    expect(r.get(2)).toEqual(["3", "9"]);
    expect(r.get(0)).toEqual(["1", "5"]);
    expect(() => sortItems([["a"], ["b"]], ["a"])).toThrow(/in none of the sets/);
  });
  it("shades the regions an expression covers", () => {
    const n2 = ["Cats", "Dogs"];
    const set = (s: string, names = n2): number[] => [...shadeRegions(s, names)].sort();
    expect(set("A ∩ B")).toEqual([3]);
    expect(set("A ∪ B")).toEqual([1, 2, 3]);
    expect(set("A - B")).toEqual([1]);
    expect(set("A'")).toEqual([0, 2]);
    expect(set("(A ∪ B)'")).toEqual([0]);
    expect(set("A ∩ B'")).toEqual([1]);
    expect(set("Cats and Dogs")).toEqual([3]);
    expect(set("cats ∪ dogs")).toEqual([1, 2, 3]);
    const n3 = ["A", "B", "C"];
    expect(set("A ∩ B ∩ C", n3)).toEqual([7]);
    expect(set("(A ∩ B) ∪ C", n3)).toEqual([3, 4, 5, 6, 7]);
    expect(set("A ∩ (B ∪ C)", n3)).toEqual([3, 5, 7]);
    expect(set("(A ∪ B ∪ C)'", n3)).toEqual([0]);
    expect(() => shadeRegions("A ∩ D", n2)).toThrow(/no set "D"/);
    expect(() => shadeRegions("A ∩", n2)).toThrow(/cannot read/);
  });
  it("lays circles out so every region exists, and the anchors fall in their regions", () => {
    for (const n of [2, 3]) {
      const cs = circles(n, { x: 0, y: 0, w: 900, h: 500 });
      const { anchors } = draw(`kit.venn({sets: ${JSON.stringify(["A", "B", "C"].slice(0, n))}, universe: true})`, "venn");
      void cs;
      for (let m = 0; m < 1 << n; m++) {
        const name = regionName(m, n);
        expect(anchors[name], name).toBeDefined();
      }
    }
    // The drawn circles (read back from the strokes): each region's anchor sits in that region.
    for (const code of ["kit.venn({sets: ['A', 'B', 'C'], outside: ['x'], regions: {AB: 'y'}})", "kit.venn({sets: [{name: 'Even', items: [2, 4, 6]}, {name: 'Three', items: [3, 6]}], outside: [1]})"]) {
      const kit = new Kit(measure);
      expect(runChunk(code, { kit: assetKitApi(kit) })).toBeNull();
      const built = kit.mark().items[0].built;
      const anchors = built?.anchors ?? {};
      const n = code.includes("'C'") ? 3 : 2;
      const cs = (built?.strokes ?? []).slice(0, n).map((pts) => {
        const xs = pts.map((q) => q[0]);
        const ys = pts.map((q) => q[1]);
        const c: Pt = [(Math.min(...xs) + Math.max(...xs)) / 2, (Math.min(...ys) + Math.max(...ys)) / 2];
        return { c, r: (Math.max(...xs) - Math.min(...xs)) / 2 };
      });
      for (let m = 0; m < 1 << n; m++) {
        const name = regionName(m, n);
        expect(maskAt(anchors[name], cs, null), `${code}: ${name}`).toBe(m);
      }
    }
  });
  it("maskAt agrees with the circles", () => {
    const cs = circles(2, { x: 0, y: 0, w: 600, h: 400 });
    expect(maskAt(cs[0].c, cs, null) & 1).toBe(1);
    const mid: Pt = [(cs[0].c[0] + cs[1].c[0]) / 2, cs[0].c[1]];
    expect(maskAt(mid, cs, null)).toBe(3);
    expect(maskAt([-50, -50], cs, null)).toBe(0);
  });
  it("explains bad input", () => {
    throws("kit.venn({sets: ['A']})", /2 or 3 sets/);
    throws("kit.venn({sets: ['A', 'B'], shade: 'A ∩ Q'})", /no set "Q"/);
    throws("kit.venn({sets: ['A', 'B'], regions: {middle: 3}})", /no region "middle"/);
    throws("kit.venn({sets: ['A', 'B'], outside: [1], universe: false})", /universal box/);
  });
});

describe("unit circle", () => {
  it("knows the exact values at the special angles", () => {
    expect(exactTrig(0)).toEqual({ cos: "1", sin: "0", tan: "0" });
    expect(exactTrig(30)).toEqual({ cos: "√3/2", sin: "1/2", tan: "√3/3" });
    expect(exactTrig(45)).toEqual({ cos: "√2/2", sin: "√2/2", tan: "1" });
    expect(exactTrig(60)).toEqual({ cos: "1/2", sin: "√3/2", tan: "√3" });
    expect(exactTrig(90)).toEqual({ cos: "0", sin: "1", tan: null });
    expect(exactTrig(120)).toEqual({ cos: "−1/2", sin: "√3/2", tan: "−√3" });
    expect(exactTrig(135)).toEqual({ cos: "−√2/2", sin: "√2/2", tan: "−1" });
    expect(exactTrig(180)).toEqual({ cos: "−1", sin: "0", tan: "0" });
    expect(exactTrig(210)).toEqual({ cos: "−√3/2", sin: "−1/2", tan: "√3/3" });
    expect(exactTrig(270)).toEqual({ cos: "0", sin: "−1", tan: null });
    expect(exactTrig(300)).toEqual({ cos: "1/2", sin: "−√3/2", tan: "−√3" });
    expect(exactTrig(330)).toEqual({ cos: "√3/2", sin: "−1/2", tan: "−√3/3" });
    expect(exactTrig(-30)).toEqual(exactTrig(330));
    expect(exactTrig(390)).toEqual(exactTrig(30));
    expect(exactTrig(40)).toBeNull();
  });
  it("matches Math.cos and Math.sin at every special angle", () => {
    const val = (s: string): number => {
      const neg = s.startsWith("−");
      const t = s.replace("−", "");
      const [num, den] = t.split("/");
      const n = num.includes("√") ? (num.split("√")[0] === "" ? 1 : Number(num.split("√")[0])) * Math.sqrt(Number(num.split("√")[1])) : Number(num);
      return (neg ? -1 : 1) * n / (den ? Number(den) : 1);
    };
    for (let a = 0; a < 360; a += 15) {
      const e = exactTrig(a);
      if (!e) continue;
      const r = (a * Math.PI) / 180;
      expect(val(e.cos), `cos ${a}`).toBeCloseTo(Math.cos(r), 9);
      expect(val(e.sin), `sin ${a}`).toBeCloseTo(Math.sin(r), 9);
      if (e.tan !== null) expect(val(e.tan), `tan ${a}`).toBeCloseTo(Math.tan(r), 9);
    }
  });
  it("converts radians and writes multiples of π", () => {
    expect(radiansToDegrees("π/6")).toBeCloseTo(30);
    expect(radiansToDegrees("3pi/4")).toBeCloseTo(135);
    expect(radiansToDegrees("-π")).toBeCloseTo(-180);
    expect(radiansToDegrees("2π")).toBeCloseTo(360);
    expect(radiansToDegrees(Math.PI / 2)).toBeCloseTo(90);
    expect(() => radiansToDegrees("half")).toThrow(/π\/6/);
    expect(piText(30)).toBe("π/6");
    expect(piText(135)).toBe("3π/4");
    expect(piText(180)).toBe("π");
    expect(piText(0)).toBe("0");
    expect(piText(40)).toBe("2π/9");
    expect(piText(1)).toBeNull();
    expect(norm(-90)).toBe(270);
    expect(norm(720)).toBe(0);
  });
  it("puts cos along the x axis and sin up to the point", () => {
    const { anchors } = draw("kit.unitCircle({degrees: 60, tan: true})", "unitCircle");
    const R = Math.hypot(anchors.point[0] - anchors.origin[0], anchors.point[1] - anchors.origin[1]);
    expect((anchors.point[0] - anchors.origin[0]) / R).toBeCloseTo(0.5);
    expect((anchors.origin[1] - anchors.point[1]) / R).toBeCloseTo(Math.sqrt(3) / 2);
    expect(anchors.cos[1]).toBe(anchors.origin[1]);
    expect(anchors.sin[0]).toBeCloseTo(anchors.point[0]);
    expect(anchors.tan[0]).toBeCloseTo(anchors.origin[0] + R);
    const q2 = draw("kit.unitCircle({degrees: 150})", "unitCircle").anchors;
    expect(q2.point[0]).toBeLessThan(q2.origin[0]);
    expect(q2.point[1]).toBeLessThan(q2.origin[1]);
  });
  it("explains bad input", () => {
    throws("kit.unitCircle({degrees: 30, radians: 'π/6'})", /not both/);
    throws("kit.unitCircle({degrees: 1000})", /two turns/);
    throws("kit.unitCircle({radians: 'lots'})", /π\/6/);
    throws("kit.unitCircle({degree: 30})", /did you mean degrees/);
  });
});

describe("math assets on the board", () => {
  it("lay out cleanly in small slots and with leaders", () => {
    for (const code of [
      "kit.numberLine({shade: 'x >= 2', slot: 'top-right'})",
      "kit.vector({a: [3, 2], slot: 'bottom-left'})",
      "kit.rightTriangle({opposite: 3, adjacent: 4, slot: 'right'})",
      "kit.venn({sets: ['A', 'B'], slot: 'left'})",
      "kit.unitCircle({degrees: 45, slot: 'right-half'})",
      "const u = kit.unitCircle({degrees: 45}); kit.leader('equal', u + '.cos'); kit.leader('legs', u + '.sin')",
    ]) {
      const kit = new Kit(measure);
      expect(runChunk(code, { kit: assetKitApi(kit) }), code).toBeNull();
      expect(kit.check(), code).toEqual([]);
    }
  });
});
