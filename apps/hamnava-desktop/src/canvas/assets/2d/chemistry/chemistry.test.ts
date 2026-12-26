import { describe, expect, it } from "vitest";
import { type Built, type Pt, Kit, hullHits, overlap } from "../../../kit";
import { atom } from "./atom";
import { ELEMENTS, findElement, ionShells } from "./elements";
import { parseEquation, parseFormula } from "./formula";
import { molecule } from "./molecule";
import { GROUPS, MOLECULES, VALENCE_ELECTRONS, countAtoms, lookupMolecule, valences } from "./molecules";
import { INDICATOR, SUBSTANCES, phScale } from "./ph-scale";
import { reaction } from "./reaction";

const measure = (text: string, font: string): number => text.length * Number(/(\d+(?:\.\d+)?)px/.exec(font)?.[1] ?? 16) * 0.55;

/** The built part `id` on `kit`. */
function built(kit: Kit, id: string): Built {
  const b = kit.mark().items.find((i) => i.id === id)?.built;
  if (!b) throw new Error(`no part ${id}`);
  return b;
}
const inRect = ([x, y]: Pt, r: { x: number; y: number; w: number; h: number }): boolean => x >= r.x - 1 && x <= r.x + r.w + 1 && y >= r.y - 1 && y <= r.y + r.h + 1;
/** No two of a part's own texts overlap. */
function ownTextsClear(b: Built): string[] {
  const out: string[] = [];
  b.texts.forEach((t, i) => b.texts.slice(i + 1).forEach((u) => { if (overlap(t.rect, u.rect)) out.push(`"${t.text}" overlaps "${u.text}"`); }));
  return out;
}

describe("element table", () => {
  it("has all 118 elements in order, each row summing to Z within shell capacity 2n²", () => {
    expect(ELEMENTS).toHaveLength(118);
    for (const e of ELEMENTS) {
      expect(e.shells.reduce((s, v) => s + v, 0), e.symbol).toBe(e.z);
      e.shells.forEach((v, k) => {
        expect(v, `${e.symbol} shell ${k + 1}`).toBeGreaterThan(0);
        expect(v, `${e.symbol} shell ${k + 1}`).toBeLessThanOrEqual(2 * (k + 1) ** 2);
      });
      expect(e.mass, e.symbol).toBeGreaterThanOrEqual(e.z);
    }
    expect(new Set(ELEMENTS.map((e) => e.symbol)).size).toBe(118);
  });

  it("matches known shell occupancies", () => {
    const known: Record<string, string> = {
      H: "1", He: "2", Li: "2,1", C: "2,4", N: "2,5", O: "2,6", F: "2,7", Ne: "2,8", Na: "2,8,1", Mg: "2,8,2", Al: "2,8,3",
      Si: "2,8,4", P: "2,8,5", S: "2,8,6", Cl: "2,8,7", Ar: "2,8,8", K: "2,8,8,1", Ca: "2,8,8,2", Sc: "2,8,9,2", Ti: "2,8,10,2",
      V: "2,8,11,2", Cr: "2,8,13,1", Mn: "2,8,13,2", Fe: "2,8,14,2", Co: "2,8,15,2", Ni: "2,8,16,2", Cu: "2,8,18,1", Zn: "2,8,18,2",
      Ga: "2,8,18,3", Br: "2,8,18,7", Kr: "2,8,18,8", Rb: "2,8,18,8,1", Sr: "2,8,18,8,2", Y: "2,8,18,9,2", Nb: "2,8,18,12,1",
      Mo: "2,8,18,13,1", Tc: "2,8,18,13,2", Ru: "2,8,18,15,1", Rh: "2,8,18,16,1", Pd: "2,8,18,18", Ag: "2,8,18,18,1",
      Sn: "2,8,18,18,4", I: "2,8,18,18,7", Xe: "2,8,18,18,8", Cs: "2,8,18,18,8,1", Ba: "2,8,18,18,8,2", La: "2,8,18,18,9,2",
      Ce: "2,8,18,19,9,2", Nd: "2,8,18,22,8,2", Gd: "2,8,18,25,9,2", Lu: "2,8,18,32,9,2", W: "2,8,18,32,12,2", Ir: "2,8,18,32,15,2",
      Pt: "2,8,18,32,17,1", Au: "2,8,18,32,18,1", Hg: "2,8,18,32,18,2", Pb: "2,8,18,32,18,4", Rn: "2,8,18,32,18,8",
      Fr: "2,8,18,32,18,8,1", Ra: "2,8,18,32,18,8,2", Ac: "2,8,18,32,18,9,2", Th: "2,8,18,32,18,10,2", U: "2,8,18,32,21,9,2",
      Pu: "2,8,18,32,24,8,2", Cm: "2,8,18,32,25,9,2", No: "2,8,18,32,32,8,2", Lr: "2,8,18,32,32,8,3", Rf: "2,8,18,32,32,10,2",
      Cn: "2,8,18,32,32,18,2", Og: "2,8,18,32,32,18,8",
    };
    for (const [sym, shells] of Object.entries(known)) expect(findElement(sym).shells.join(","), sym).toBe(shells);
  });

  it("knows mass numbers of the most common isotope", () => {
    const neutrons = (s: string): number => findElement(s).mass - findElement(s).z;
    expect(neutrons("C")).toBe(6);
    expect(neutrons("Na")).toBe(12);
    expect(neutrons("Cl")).toBe(18);
    expect(neutrons("Fe")).toBe(30);
    expect(neutrons("Au")).toBe(118);
    expect(neutrons("U")).toBe(146);
  });

  it("finds elements by symbol, name, number and spelling variants", () => {
    expect(findElement("Na").z).toBe(11);
    expect(findElement("na").z).toBe(11);
    expect(findElement("sodium").z).toBe(11);
    expect(findElement(11).symbol).toBe("Na");
    expect(findElement("26").symbol).toBe("Fe");
    expect(findElement("aluminum").symbol).toBe("Al");
    expect(findElement("sulphur").symbol).toBe("S");
    expect(() => findElement("sodum")).toThrow(/did you mean sodium/);
    expect(() => findElement(0)).toThrow(/1 \(hydrogen\) to 118/);
    expect(() => findElement(undefined)).toThrow(Error);
  });

  it("forms ions from the outer shell", () => {
    expect(ionShells(findElement("Na").shells, 1)).toEqual([2, 8]);
    expect(ionShells(findElement("Cl").shells, -1)).toEqual([2, 8, 8]);
    expect(ionShells(findElement("O").shells, -2)).toEqual([2, 8]);
    expect(ionShells(findElement("Fe").shells, 2)).toEqual([2, 8, 14]);
    expect(ionShells(findElement("Fe").shells, 3)).toEqual([2, 8, 13]);
    expect(ionShells(findElement("H").shells, 1)).toEqual([]);
    expect(ionShells(findElement("H").shells, -1)).toEqual([2]);
  });
});

describe("molecule table", () => {
  it("satisfies every atom's valence", () => {
    for (const m of MOLECULES) {
      m.atoms.forEach((a, i) => {
        const bonds = m.bonds.filter((b) => b.a === i || b.b === i).reduce((s, b) => s + b.order, 0) + (a.hidden ?? 0);
        expect(valences(a.el, a.charge ?? 0), `${m.name}: ${a.el}${i} has ${bonds} bonds`).toContain(bonds);
      });
    }
  });

  it("draws exactly the atoms of its formula, and the charges sum to zero", () => {
    for (const m of MOLECULES) {
      expect(Object.fromEntries(countAtoms(m)), m.name).toEqual(Object.fromEntries(parseFormula(m.formula)));
      expect(m.atoms.reduce((s, a) => s + (a.charge ?? 0), 0), m.name).toBe(0);
    }
  });

  it("has whole lone pairs everywhere", () => {
    for (const m of MOLECULES) {
      m.atoms.forEach((a, i) => {
        if (GROUPS[a.el]) return;
        const bonds = m.bonds.filter((b) => b.a === i || b.b === i).reduce((s, b) => s + b.order, 0) + (a.hidden ?? 0);
        const lone = (VALENCE_ELECTRONS[a.el] - (a.charge ?? 0) - bonds) / 2;
        expect(Number.isInteger(lone) && lone >= 0, `${m.name}: ${a.el}${i}`).toBe(true);
      });
    }
  });

  it("has the right bonds and shapes", () => {
    const orders = (name: string): number[] => (lookupMolecule(name)?.bonds ?? []).map((b) => b.order).sort();
    expect(orders("carbon dioxide")).toEqual([2, 2]);
    expect(orders("nitrogen")).toEqual([3]);
    expect(orders("oxygen")).toEqual([2]);
    expect(orders("ethyne")).toEqual([1, 1, 3]);
    expect(orders("ethene")).toEqual([1, 1, 1, 1, 2]);
    expect(orders("benzene").filter((o) => o === 2)).toHaveLength(3);
    const angle = (name: string): number => {
      const m = lookupMolecule(name);
      if (!m) throw new Error(name);
      const [c, a, b] = [m.atoms[0], m.atoms[m.bonds[0].b], m.atoms[m.bonds[1].b]];
      const u = Math.atan2(a.y - c.y, a.x - c.x);
      const v = Math.atan2(b.y - c.y, b.x - c.x);
      const d = Math.abs(((u - v) * 180) / Math.PI) % 360;
      return Math.min(d, 360 - d);
    };
    expect(angle("water")).toBeCloseTo(104.5, 1);
    expect(angle("carbon dioxide")).toBeCloseTo(180, 1);
    expect(angle("hydrogen sulfide")).toBeCloseTo(92, 0);
    expect(lookupMolecule("water")?.atoms.length).toBe(3);
  });

  it("finds molecules by name, alias and formula", () => {
    expect(lookupMolecule("H2O")?.name).toBe("water");
    expect(lookupMolecule("Carbon Dioxide")?.name).toBe("carbon dioxide");
    expect(lookupMolecule("ethylene")?.name).toBe("ethene");
    expect(lookupMolecule("C2H5OH")?.name).toBe("ethanol");
    expect(lookupMolecule("C6H12O6")?.name).toBe("glucose");
    expect(MOLECULES.length).toBeGreaterThanOrEqual(20);
  });
});

describe("formula and equation parser", () => {
  const counts = (f: string): Record<string, number> => Object.fromEntries(parseFormula(f));
  it("counts atoms through brackets and hydrates", () => {
    expect(counts("H2O")).toEqual({ H: 2, O: 1 });
    expect(counts("Ca(OH)2")).toEqual({ Ca: 1, O: 2, H: 2 });
    expect(counts("Mg3(PO4)2")).toEqual({ Mg: 3, P: 2, O: 8 });
    expect(counts("K4[Fe(CN)6]")).toEqual({ K: 4, Fe: 1, C: 6, N: 6 });
    expect(counts("CuSO4·5H2O")).toEqual({ Cu: 1, S: 1, O: 9, H: 10 });
    expect(counts("CO")).toEqual({ C: 1, O: 1 });
    expect(counts("Co")).toEqual({ Co: 1 });
  });

  it("rejects bad formulas with a helpful message", () => {
    expect(() => parseFormula("h2o")).toThrow(/capital/);
    expect(() => parseFormula("Xy2")).toThrow(/unknown element/);
    expect(() => parseFormula("Ca(OH2")).toThrow(/closing/);
  });

  it("finds balanced equations balanced", () => {
    for (const eq of [
      "2H2 + O2 -> 2H2O", "CH4 + 2O2 -> CO2 + 2H2O", "Ca(OH)2 + 2HCl -> CaCl2 + 2H2O", "CuSO4·5H2O -> CuSO4 + 5H2O",
      "2Fe2O3 + 3C -> 4Fe + 3CO2", "C6H12O6 + 6O2 -> 6CO2 + 6H2O", "2H2(g) + O2(g) → 2H2O(l)", "N2 + 3H2 <=> 2NH3",
      "Ag+ + Cl- -> AgCl", "Ag^+(aq) + Cl^-(aq) -> AgCl(s)", "Cu^{2+}(aq) + 2e^- -> Cu(s)", "H2 + 1/2 O2 -> H2O", "2H2+O2=2H2O",
    ]) {
      expect(parseEquation(eq).balanced, eq).toBe(true);
    }
  });

  it("finds unbalanced equations unbalanced and says which element", () => {
    const e = parseEquation("H2 + O2 -> H2O");
    expect(e.balanced).toBe(false);
    expect(e.tally).toEqual([{ element: "H", left: 2, right: 2 }, { element: "O", left: 2, right: 1 }]);
    expect(parseEquation("Fe + O2 -> Fe2O3").balanced).toBe(false);
    expect(parseEquation("Cu^{2+} + e^- -> Cu").balanced).toBe(false);
  });

  it("reads coefficients, states, charges and the reversible arrow", () => {
    const e = parseEquation("N2(g) + 3H2(g) ⇌ 2NH3(g)");
    expect(e.reversible).toBe(true);
    expect(e.left[1]).toMatchObject({ coef: 3, formula: "H2", state: "g" });
    const ions = parseEquation("Fe3+ + 3OH- -> Fe(OH)3(s)");
    expect(ions.left.map((t) => t.charge)).toEqual([3, -1]);
    expect(ions.balanced).toBe(true);
    expect(() => parseEquation("H2 + O2")).toThrow(/no arrow/);
    expect(() => parseEquation("-> H2O")).toThrow(/reactants/);
  });
});

describe("atom part", () => {
  it("puts its anchors on the nucleus and the shells", () => {
    const kit = new Kit(measure);
    const id = atom(kit, "Na", { valence: true });
    const b = built(kit, id);
    const a = b.anchors ?? {};
    const [nx, ny] = a.nucleus;
    const r = (p: Pt): number => Math.hypot(p[0] - nx, p[1] - ny);
    expect(r(a.shell1)).toBeLessThan(r(a.shell2));
    expect(r(a.shell2)).toBeLessThan(r(a.shell3));
    expect(r(a.valence)).toBeCloseTo(r(a.shell3), 0);
    expect(a.outer).toEqual(a.shell3);
    expect(a.shell4).toBeUndefined();
    expect(b.texts.map((t) => t.text)).toEqual(expect.arrayContaining(["11 p^{+}", "12 n", "Na", "sodium", "2,8,1"]));
  });

  it("draws ions with the right shells, and clamps the charge", () => {
    const kit = new Kit(measure);
    const na = built(kit, atom(kit, "Na+"));
    expect(na.texts.map((t) => t.text)).toEqual(expect.arrayContaining(["Na^{+}", "sodium ion", "2,8"]));
    const o = built(kit, atom(kit, "O", { charge: -2, slot: "left" }));
    expect(o.texts.map((t) => t.text)).toEqual(expect.arrayContaining(["O^{2−}", "oxide ion", "2,8"]));
    const big = built(kit, atom(kit, "Fe", { charge: 9, slot: "right" }));
    expect(big.texts.map((t) => t.text)).toContain("Fe^{4+}");
  });

  it("answers bad input with a helpful Error", () => {
    const kit = new Kit(measure);
    expect(() => atom(kit)).toThrow(/symbol like 'Na'/);
    expect(() => atom(kit, "Sodim")).toThrow(/did you mean/);
    expect(() => atom(kit, "Na", { charge: "lots" })).toThrow(/whole number/);
  });

  it("lays out every element cleanly, in a wide and a narrow slot", () => {
    for (const slot of ["full", "left"]) {
      for (const e of ELEMENTS) {
        const kit = new Kit(measure);
        const b = built(kit, atom(kit, e.z, { slot }));
        expect(ownTextsClear(b), `${e.symbol} in ${slot}`).toEqual([]);
        expect(kit.check(), `${e.symbol} in ${slot}`).toEqual([]);
      }
    }
  });
});

describe("molecule part", () => {
  it("names atom and bond anchors and places them on the atoms", () => {
    const kit = new Kit(measure);
    const b = built(kit, molecule(kit, "water"));
    const a = b.anchors ?? {};
    expect(Object.keys(a).sort()).toEqual(["H1", "H2", "O", "O-H1", "O-H2", "center"]);
    const lp = built(kit, molecule(kit, "water", { slot: "left", lonePairs: true })).anchors ?? {};
    expect(lp.lonePair1[1]).toBeLessThan(lp.O[1]); // the pairs sit above O, away from the H atoms
    expect(lp.lonePair2).toBeDefined();
    expect(lp.lonePair3).toBeUndefined();
    expect(a.H1[1]).toBeGreaterThan(a.O[1]); // the H atoms hang below O
    expect(a.H1[0]).toBeLessThan(a.O[0]);
    expect(a.H2[0]).toBeGreaterThan(a.O[0]);
    for (const p of Object.values(a)) expect(inRect(p, b.bounds)).toBe(true);
    expect(hullHits(b.hull ?? [], { x: a.O[0] - 1, y: a.O[1] - 1, w: 2, h: 2 }, 0)).toBe(true);
  });

  it("adds lone pairs only when asked", () => {
    const kit = new Kit(measure);
    const plain = built(kit, molecule(kit, "water", { slot: "left" }));
    const pairs = built(kit, molecule(kit, "water", { slot: "right", lonePairs: true }));
    expect(Object.keys(plain.anchors ?? {}).some((k) => k.startsWith("lonePair"))).toBe(false);
    expect(Object.keys(pairs.anchors ?? {}).filter((k) => k.startsWith("lonePair"))).toHaveLength(2);
  });

  it("names the nearest molecules when it does not know one", () => {
    const kit = new Kit(measure);
    expect(() => molecule(kit, "watr")).toThrow(/did you mean water/);
    expect(() => molecule(kit, "unobtainium")).toThrow(/known molecules: water/);
    expect(() => molecule(kit)).toThrow(/kit.molecule\('water'\)/);
  });

  it("lays out every molecule cleanly, in a wide and a narrow slot", () => {
    for (const slot of ["full", "left"]) {
      for (const m of MOLECULES) {
        for (const lonePairs of [false, true]) {
          const kit = new Kit(measure);
          const b = built(kit, molecule(kit, m.name, { slot, lonePairs }));
          expect(ownTextsClear(b), `${m.name} in ${slot}`).toEqual([]);
          expect(kit.check(), `${m.name} in ${slot}`).toEqual([]);
        }
      }
    }
  });
});

describe("reaction part", () => {
  it("anchors each term and the arrow, left to right", () => {
    const kit = new Kit(measure);
    const a = built(kit, reaction(kit, "2H2 + O2 -> 2H2O")).anchors ?? {};
    expect(a.reactant1[0]).toBeLessThan(a.reactant2[0]);
    expect(a.reactant2[0]).toBeLessThan(a.arrow[0]);
    expect(a.arrow[0]).toBeLessThan(a.product1[0]);
    expect(a.status).toBeDefined();
  });

  it("says plainly when an equation does not balance", () => {
    const kit = new Kit(measure);
    const ok = built(kit, reaction(kit, "2H2 + O2 -> 2H2O", { slot: "top-left" }));
    expect(ok.texts.some((t) => t.text.startsWith("balanced"))).toBe(true);
    const bad = built(kit, reaction(kit, "H2 + O2 -> H2O", { slot: "bottom-left", tally: true }));
    const status = bad.texts.find((t) => t.text.startsWith("not balanced"));
    expect(status?.text).toBe("not balanced: O 2 left, 1 right");
    expect(bad.texts.filter((t) => t.text === "O 2" || t.text === "O 1")).toHaveLength(2);
  });

  it("answers bad input with a helpful Error", () => {
    const kit = new Kit(measure);
    expect(() => reaction(kit)).toThrow(/kit.reaction\('2H2 \+ O2 -> 2H2O'\)/);
    expect(() => reaction(kit, "water to steam")).toThrow(/no arrow/);
    expect(() => reaction(kit, "h2 + o2 -> h2o")).toThrow(/capital/);
    expect(() => reaction(kit, "H2 + O2 -> H2O", { label: 5 })).toThrow(/short text/);
  });

  it("lays out cleanly with labels and tally, wide and narrow", () => {
    for (const slot of ["full", "left-half", "left"]) {
      const kit = new Kit(measure);
      const b = built(kit, reaction(kit, "Ca(OH)2(aq) + 2HCl(aq) -> CaCl2(aq) + 2H2O(l)", { slot, tally: true, label: "neutralisation", below: "ΔH < 0" }));
      expect(ownTextsClear(b), slot).toEqual([]);
      expect(kit.check(), slot).toEqual([]);
    }
  });
});

describe("pH scale part", () => {
  it("has the 15 indicator colours, red to purple, and anchors on the bar", () => {
    expect(INDICATOR).toHaveLength(15);
    const kit = new Kit(measure);
    const b = built(kit, phScale(kit));
    const a = b.anchors ?? {};
    for (let i = 0; i < 15; i++) expect(a[`ph${i}`], `ph${i}`).toBeDefined();
    for (let i = 1; i < 15; i++) expect(a[`ph${i}`][0]).toBeGreaterThan(a[`ph${i - 1}`][0]);
    expect(a.neutral[0]).toBeCloseTo(a.ph7[0], 5);
    expect(a.acidic[0]).toBeLessThan(a.ph7[0]);
    expect(a.alkaline[0]).toBeGreaterThan(a.ph7[0]);
  });

  it("places substances at their real pH", () => {
    const ph = (n: string): number | undefined => SUBSTANCES.find((s) => s.name === n)?.ph;
    expect(ph("lemon juice")).toBe(2);
    expect(ph("pure water")).toBe(7);
    expect(ph("blood")).toBeCloseTo(7.4);
    expect(ph("bleach")).toBeGreaterThanOrEqual(12);
    expect(ph("stomach acid")).toBeLessThan(2);
    const kit = new Kit(measure);
    const a = built(kit, phScale(kit, { markers: ["lemon juice", "bleach", { ph: 5.5, label: "skin" }] })).anchors ?? {};
    const x = (v: number): number => a.ph0[0] + ((a.ph14[0] - a.ph0[0]) * v) / 14;
    expect(a.lemonJuice[0]).toBeCloseTo(x(2), 5);
    expect(a.bleach[0]).toBeCloseTo(x(12.5), 5);
    expect(a.skin[0]).toBeCloseTo(x(5.5), 5);
  });

  it("clamps custom markers into 0-14 and rejects unknown substances", () => {
    const kit = new Kit(measure);
    const a = built(kit, phScale(kit, { markers: [{ ph: 20, label: "too high" }] })).anchors ?? {};
    expect(a.tooHigh[0]).toBeCloseTo(a.ph14[0], 5);
    expect(() => phScale(kit, { markers: ["lemmon juice"] })).toThrow(/did you mean lemon juice/);
    expect(() => phScale(kit, { markers: [{ label: "x" }] })).toThrow(/\{ph: 5.5, label/);
    expect(() => phScale(kit, "acid")).toThrow(/phScale takes options/);
  });

  it("keeps every marker name clear of the others, even crowded and narrow", () => {
    const all = SUBSTANCES.slice(0, 10).map((s) => s.name);
    for (const slot of ["full", "left", "top-left"]) {
      for (const markers of [true, all, all.slice(5)]) {
        const kit = new Kit(measure);
        const b = built(kit, phScale(kit, { markers, slot }));
        expect(ownTextsClear(b), `${slot} ${JSON.stringify(markers)}`).toEqual([]);
        expect(kit.check(), slot).toEqual([]);
      }
    }
  });
});
