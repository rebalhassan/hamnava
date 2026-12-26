// The molecule table: every atom placed in 2D (bond length 1, y up) and every bond with its order, for the
// structural formula `kit.molecule` draws. Geometry follows the real shape where a flat drawing can show it.

/** One atom: an element symbol or a condensed group ("OH", "CH2OH") drawn as one label. */
export interface MolAtom {
  el: string; x: number; y: number;
  /** Formal charge. */
  charge?: number;
  /** Hydrogens bonded here but not drawn (the simplified Haworth ring of glucose). */
  hidden?: number;
}
/** A bond between atoms `a` and `b` (indexes); `bold` is the near edge of a ring in perspective; `over` passes in
 *  front of the ring, so it is drawn last with a gap where it crosses a ring bond. */
export interface MolBond { a: number; b: number; order: 1 | 2 | 3; bold?: boolean; over?: boolean }
export interface Molecule {
  name: string; formula: string; aliases: string[];
  atoms: MolAtom[]; bonds: MolBond[];
  /** What the drawing shows and what it cannot (a 3D shape drawn flat). */
  note: string;
}

/** Condensed groups: what they contain and how many bonds they make. */
export const GROUPS: Record<string, { atoms: Record<string, number>; valence: number }> = {
  OH: { atoms: { O: 1, H: 1 }, valence: 1 },
  CH2OH: { atoms: { C: 1, H: 3, O: 1 }, valence: 1 },
};

const RAD = Math.PI / 180;

class Draft {
  atoms: MolAtom[] = [];
  bonds: MolBond[] = [];
  /** Adds an atom at (x, y). */
  at(el: string, x: number, y: number, extra: Partial<MolAtom> = {}): number {
    this.atoms.push({ el, x, y, ...extra });
    return this.atoms.length - 1;
  }
  /** Adds an atom one bond length from `from` at `deg` degrees (0 = right, 90 = up) and bonds it. */
  from(from: number, el: string, deg: number, order: 1 | 2 | 3 = 1, extra: Partial<MolAtom> = {}, len = 1): number {
    const f = this.atoms[from];
    const i = this.at(el, f.x + Math.cos(deg * RAD) * len, f.y + Math.sin(deg * RAD) * len, extra);
    this.bond(from, i, order);
    return i;
  }
  bond(a: number, b: number, order: 1 | 2 | 3 = 1, bold = false): void {
    this.bonds.push({ a, b, order, ...(bold ? { bold } : {}) });
  }
}

function mol(name: string, formula: string, aliases: string[], note: string, build: (d: Draft) => void): Molecule {
  const d = new Draft();
  build(d);
  return { name, formula, aliases, note, atoms: d.atoms, bonds: d.bonds };
}

/** Hydrogens on `c` at each angle. */
const hs = (d: Draft, c: number, ...degs: number[]): void => { for (const a of degs) d.from(c, "H", a); };

export const MOLECULES: readonly Molecule[] = [
  mol("water", "H2O", ["dihydrogen monoxide", "h2o"], "bent: H-O-H angle 104.5°, two lone pairs on O", (d) => {
    const o = d.at("O", 0, 0);
    hs(d, o, 270 - 52.25, 270 + 52.25);
  }),
  mol("carbon dioxide", "CO2", ["co2"], "linear: O=C=O, 180°", (d) => {
    const c = d.at("C", 0, 0);
    d.from(c, "O", 180, 2);
    d.from(c, "O", 0, 2);
  }),
  mol("methane", "CH4", ["natural gas", "ch4", "marsh gas"], "tetrahedral (109.5°) drawn flat as a cross", (d) => {
    const c = d.at("C", 0, 0);
    hs(d, c, 90, 180, 270, 0);
  }),
  mol("ammonia", "NH3", ["nh3"], "trigonal pyramid: H-N-H 107°, one lone pair on N", (d) => {
    const n = d.at("N", 0, 0);
    hs(d, n, 200, 270, 340);
  }),
  mol("oxygen", "O2", ["o2", "dioxygen", "oxygen gas"], "O=O double bond", (d) => {
    const a = d.at("O", 0, 0);
    d.from(a, "O", 0, 2);
  }),
  mol("nitrogen", "N2", ["n2", "dinitrogen", "nitrogen gas"], "N≡N triple bond", (d) => {
    const a = d.at("N", 0, 0);
    d.from(a, "N", 0, 3);
  }),
  mol("hydrogen", "H2", ["h2", "dihydrogen", "hydrogen gas"], "H-H single bond", (d) => {
    const a = d.at("H", 0, 0);
    d.from(a, "H", 0);
  }),
  mol("chlorine", "Cl2", ["cl2", "chlorine gas"], "Cl-Cl single bond, three lone pairs on each Cl", (d) => {
    const a = d.at("Cl", 0, 0);
    d.from(a, "Cl", 0);
  }),
  mol("hydrogen chloride", "HCl", ["hcl", "hydrochloric acid"], "H-Cl single bond", (d) => {
    const a = d.at("H", 0, 0);
    d.from(a, "Cl", 0);
  }),
  mol("hydrogen fluoride", "HF", ["hf", "hydrofluoric acid"], "H-F single bond", (d) => {
    const a = d.at("H", 0, 0);
    d.from(a, "F", 0);
  }),
  mol("carbon monoxide", "CO", ["co"], "C≡O triple bond (one dative), formal charges C− and O+", (d) => {
    const c = d.at("C", 0, 0, { charge: -1 });
    d.from(c, "O", 0, 3, { charge: 1 });
  }),
  mol("ozone", "O3", ["o3", "trioxygen"], "bent: 117°, one double and one single bond (two resonance forms)", (d) => {
    const o = d.at("O", 0, 0, { charge: 1 });
    d.from(o, "O", 270 - 58.4, 2);
    d.from(o, "O", 270 + 58.4, 1, { charge: -1 });
  }),
  mol("hydrogen peroxide", "H2O2", ["h2o2", "peroxide"], "H-O-O-H, single O-O bond", (d) => {
    const a = d.at("O", 0, 0);
    const b = d.from(a, "O", 0);
    d.from(a, "H", 130);
    d.from(b, "H", -50);
  }),
  mol("hydrogen sulfide", "H2S", ["h2s", "hydrogen sulphide", "rotten egg gas"], "bent: H-S-H 92°", (d) => {
    const s = d.at("S", 0, 0);
    hs(d, s, 270 - 46, 270 + 46);
  }),
  mol("sulfur dioxide", "SO2", ["so2", "sulphur dioxide"], "bent: 119°, one lone pair on S", (d) => {
    const s = d.at("S", 0, 0);
    d.from(s, "O", 270 - 59.5, 2);
    d.from(s, "O", 270 + 59.5, 2);
  }),
  mol("sulfuric acid", "H2SO4", ["h2so4", "sulphuric acid", "battery acid"], "S with two S=O and two S-OH (tetrahedral, drawn flat)", (d) => {
    const s = d.at("S", 0, 0);
    d.from(s, "O", 90, 2);
    d.from(s, "O", 270, 2);
    d.from(d.from(s, "O", 180), "H", 180);
    d.from(d.from(s, "O", 0), "H", 0);
  }),
  mol("nitric acid", "HNO3", ["hno3"], "planar: N+ with N=O, N-O− and N-OH", (d) => {
    const n = d.at("N", 0, 0, { charge: 1 });
    d.from(n, "O", 90, 2);
    d.from(n, "O", 330, 1, { charge: -1 });
    d.from(d.from(n, "O", 210), "H", 180);
  }),
  mol("methanol", "CH3OH", ["ch4o", "methyl alcohol", "wood alcohol"], "CH3-OH", (d) => {
    const c = d.at("C", 0, 0);
    hs(d, c, 90, 180, 270);
    d.from(d.from(c, "O", 0), "H", 0);
  }),
  mol("ethanol", "C2H5OH", ["c2h6o", "ch3ch2oh", "alcohol", "ethyl alcohol", "drinking alcohol"], "CH3-CH2-OH", (d) => {
    const c1 = d.at("C", 0, 0);
    const c2 = d.from(c1, "C", 0);
    hs(d, c1, 90, 180, 270);
    hs(d, c2, 90, 270);
    d.from(d.from(c2, "O", 0), "H", 0);
  }),
  mol("ethane", "C2H6", ["c2h6"], "CH3-CH3, each C tetrahedral drawn flat", (d) => {
    const c1 = d.at("C", 0, 0);
    const c2 = d.from(c1, "C", 0);
    hs(d, c1, 90, 180, 270);
    hs(d, c2, 90, 0, 270);
  }),
  mol("propane", "C3H8", ["c3h8", "lpg"], "CH3-CH2-CH3", (d) => {
    const c1 = d.at("C", 0, 0);
    const c2 = d.from(c1, "C", 0);
    const c3 = d.from(c2, "C", 0);
    hs(d, c1, 90, 180, 270);
    hs(d, c2, 90, 270);
    hs(d, c3, 90, 0, 270);
  }),
  mol("ethene", "C2H4", ["c2h4", "ethylene"], "planar: C=C double bond, H-C-H about 120°", (d) => {
    const c1 = d.at("C", 0, 0);
    const c2 = d.from(c1, "C", 0, 2);
    hs(d, c1, 120, 240);
    hs(d, c2, 60, 300);
  }),
  mol("ethyne", "C2H2", ["c2h2", "acetylene"], "linear: H-C≡C-H, 180°", (d) => {
    const c1 = d.at("C", 0, 0);
    const c2 = d.from(c1, "C", 0, 3);
    d.from(c1, "H", 180);
    d.from(c2, "H", 0);
  }),
  mol("formaldehyde", "CH2O", ["methanal", "ch2o", "hcho"], "planar: C=O with two C-H, about 120°", (d) => {
    const c = d.at("C", 0, 0);
    d.from(c, "O", 90, 2);
    hs(d, c, 210, 330);
  }),
  mol("acetic acid", "CH3COOH", ["ethanoic acid", "c2h4o2", "vinegar"], "CH3-COOH: the carboxyl group C(=O)-OH", (d) => {
    const c1 = d.at("C", 0, 0);
    const c2 = d.from(c1, "C", 0);
    hs(d, c1, 90, 180, 270);
    d.from(c2, "O", 60, 2);
    d.from(d.from(c2, "O", -60), "H", 0);
  }),
  mol("urea", "CO(NH2)2", ["ch4n2o", "carbamide"], "C=O with two NH2 groups", (d) => {
    const c = d.at("C", 0, 0);
    d.from(c, "O", 90, 2);
    const n1 = d.from(c, "N", 210);
    const n2 = d.from(c, "N", 330);
    hs(d, n1, 150, 270);
    hs(d, n2, 30, 270);
  }),
  mol("benzene", "C6H6", ["c6h6", "benzene ring", "aromatic ring"], "flat hexagon, 120°; alternating double bonds (Kekulé form), really six equal bonds", (d) => {
    const cs = Array.from({ length: 6 }, (_, k) => d.at("C", Math.cos((90 + 60 * k) * RAD), Math.sin((90 + 60 * k) * RAD)));
    cs.forEach((c, k) => d.bond(c, cs[(k + 1) % 6], k % 2 === 0 ? 2 : 1));
    cs.forEach((c, k) => d.from(c, "H", 90 + 60 * k));
  }),
  mol("glucose", "C6H12O6", ["c6h12o6", "blood sugar", "dextrose", "sugar", "alpha glucose", "glucose ring"], "α-D-glucose as a Haworth ring: five C and one O; OH on C1 down (α), C2 down, C3 up, C4 down, CH2OH on C5 up; ring H not drawn", (d) => {
    // A flattened hexagon seen from the front and above: C1 right, C2 and C3 on the near (bold) edge, C4 left,
    // C5 and the ring O on the far edge, drawn shorter. Up groups end above the far edge, down groups below the
    // near edge; C3's up bond passes in front of the ring face, as in a printed Haworth projection.
    const c1 = d.at("C", 1.9, 0, { hidden: 1 });
    const c2 = d.at("C", 0.95, -0.45, { hidden: 1 });
    const c3 = d.at("C", -0.95, -0.45, { hidden: 1 });
    const c4 = d.at("C", -1.9, 0, { hidden: 1 });
    const c5 = d.at("C", -0.45, 0.45, { hidden: 1 });
    const o = d.at("O", 0.45, 0.45);
    d.bond(c1, c2, 1, true);
    d.bond(c2, c3, 1, true);
    d.bond(c3, c4, 1, true);
    d.bond(c4, c5);
    d.bond(c5, o);
    d.bond(o, c1);
    d.from(c1, "OH", 270, 1, {}, 0.8);
    d.from(c2, "OH", 270, 1, {}, 0.8);
    d.from(c3, "OH", 90, 1, {}, 1.4);
    d.bonds[d.bonds.length - 1].over = true;
    d.from(c4, "OH", 270, 1, {}, 0.8);
    d.from(c5, "CH2OH", 90, 1, {}, 1.05);
  }),
];

/** How many bonds each element makes, by formal charge (a positive N makes 4, a negative O makes 1). */
export function valences(el: string, charge = 0): number[] {
  const group = GROUPS[el];
  if (group) return [group.valence];
  const base: Record<string, number[]> = { H: [1], C: [4], N: [3], O: [2], F: [1], Cl: [1], Br: [1], I: [1], S: [2, 4, 6], P: [3, 5] };
  const v = base[el] ?? [];
  if (charge === 0) return v;
  // N+ and O+ make one more bond, O− and C− one fewer (C− in CO has three bonds and a lone pair).
  if (el === "C") return [4 - Math.abs(charge)];
  return v.map((n) => n + charge);
}

/** Valence electrons of the elements molecules use, for lone pairs. */
export const VALENCE_ELECTRONS: Record<string, number> = { H: 1, C: 4, N: 5, O: 6, F: 7, Cl: 7, Br: 7, I: 7, S: 6, P: 5 };

/** The atoms in a molecule from its drawing, groups and hidden hydrogens included. */
export function countAtoms(m: Molecule): Map<string, number> {
  const out = new Map<string, number>();
  const add = (el: string, n: number): void => { out.set(el, (out.get(el) ?? 0) + n); };
  for (const a of m.atoms) {
    const g = GROUPS[a.el];
    if (g) for (const [el, n] of Object.entries(g.atoms)) add(el, n);
    else add(a.el, 1);
    if (a.hidden) add("H", a.hidden);
  }
  return out;
}

const key = (s: string): string => s.toLowerCase().replace(/[\s_-]+/g, "");
const BY_KEY = new Map<string, Molecule>();
for (const m of MOLECULES) {
  for (const k of [m.name, ...m.aliases]) BY_KEY.set(key(k), m);
}

/** The molecule for a name, alias or formula ("water", "H2O", "ethylene"), or undefined. */
export function lookupMolecule(name: string): Molecule | undefined {
  return MOLECULES.find((m) => m.formula === name.trim()) ?? BY_KEY.get(key(name));
}

/** Every name the table knows, for did-you-mean hints. */
export const MOLECULE_NAMES: readonly string[] = MOLECULES.map((m) => m.name);
