// The periodic table as the chemistry assets need it: symbol, name, mass number of the most common isotope (the
// longest-lived one for radioactive elements) and the electrons in each shell of the neutral atom in its ground state.
import { hint } from "../../../nearest";

/** One element. `shells` lists the electrons in shells n = 1, 2, 3, ... of the neutral atom. */
export interface Element { z: number; symbol: string; name: string; mass: number; shells: number[] }

// [symbol, name, mass number], in order of atomic number.
const TABLE: [string, string, number][] = [
  ["H", "hydrogen", 1], ["He", "helium", 4], ["Li", "lithium", 7], ["Be", "beryllium", 9], ["B", "boron", 11],
  ["C", "carbon", 12], ["N", "nitrogen", 14], ["O", "oxygen", 16], ["F", "fluorine", 19], ["Ne", "neon", 20],
  ["Na", "sodium", 23], ["Mg", "magnesium", 24], ["Al", "aluminium", 27], ["Si", "silicon", 28], ["P", "phosphorus", 31],
  ["S", "sulfur", 32], ["Cl", "chlorine", 35], ["Ar", "argon", 40], ["K", "potassium", 39], ["Ca", "calcium", 40],
  ["Sc", "scandium", 45], ["Ti", "titanium", 48], ["V", "vanadium", 51], ["Cr", "chromium", 52], ["Mn", "manganese", 55],
  ["Fe", "iron", 56], ["Co", "cobalt", 59], ["Ni", "nickel", 58], ["Cu", "copper", 63], ["Zn", "zinc", 64],
  ["Ga", "gallium", 69], ["Ge", "germanium", 74], ["As", "arsenic", 75], ["Se", "selenium", 80], ["Br", "bromine", 79],
  ["Kr", "krypton", 84], ["Rb", "rubidium", 85], ["Sr", "strontium", 88], ["Y", "yttrium", 89], ["Zr", "zirconium", 90],
  ["Nb", "niobium", 93], ["Mo", "molybdenum", 98], ["Tc", "technetium", 98], ["Ru", "ruthenium", 102], ["Rh", "rhodium", 103],
  ["Pd", "palladium", 106], ["Ag", "silver", 107], ["Cd", "cadmium", 114], ["In", "indium", 115], ["Sn", "tin", 120],
  ["Sb", "antimony", 121], ["Te", "tellurium", 130], ["I", "iodine", 127], ["Xe", "xenon", 132], ["Cs", "caesium", 133],
  ["Ba", "barium", 138], ["La", "lanthanum", 139], ["Ce", "cerium", 140], ["Pr", "praseodymium", 141], ["Nd", "neodymium", 142],
  ["Pm", "promethium", 145], ["Sm", "samarium", 152], ["Eu", "europium", 153], ["Gd", "gadolinium", 158], ["Tb", "terbium", 159],
  ["Dy", "dysprosium", 164], ["Ho", "holmium", 165], ["Er", "erbium", 166], ["Tm", "thulium", 169], ["Yb", "ytterbium", 174],
  ["Lu", "lutetium", 175], ["Hf", "hafnium", 180], ["Ta", "tantalum", 181], ["W", "tungsten", 184], ["Re", "rhenium", 187],
  ["Os", "osmium", 192], ["Ir", "iridium", 193], ["Pt", "platinum", 195], ["Au", "gold", 197], ["Hg", "mercury", 202],
  ["Tl", "thallium", 205], ["Pb", "lead", 208], ["Bi", "bismuth", 209], ["Po", "polonium", 209], ["At", "astatine", 210],
  ["Rn", "radon", 222], ["Fr", "francium", 223], ["Ra", "radium", 226], ["Ac", "actinium", 227], ["Th", "thorium", 232],
  ["Pa", "protactinium", 231], ["U", "uranium", 238], ["Np", "neptunium", 237], ["Pu", "plutonium", 244], ["Am", "americium", 243],
  ["Cm", "curium", 247], ["Bk", "berkelium", 247], ["Cf", "californium", 251], ["Es", "einsteinium", 252], ["Fm", "fermium", 257],
  ["Md", "mendelevium", 258], ["No", "nobelium", 259], ["Lr", "lawrencium", 266], ["Rf", "rutherfordium", 267], ["Db", "dubnium", 268],
  ["Sg", "seaborgium", 269], ["Bh", "bohrium", 270], ["Hs", "hassium", 269], ["Mt", "meitnerium", 278], ["Ds", "darmstadtium", 281],
  ["Rg", "roentgenium", 282], ["Cn", "copernicium", 285], ["Nh", "nihonium", 286], ["Fl", "flerovium", 289], ["Mc", "moscovium", 290],
  ["Lv", "livermorium", 293], ["Ts", "tennessine", 294], ["Og", "oganesson", 294],
];

// Subshells in the order they fill (the Madelung rule), as [shell n, capacity].
const FILL: [number, number][] = [
  [1, 2], [2, 2], [2, 6], [3, 2], [3, 6], [4, 2], [3, 10], [4, 6], [5, 2], [4, 10], [5, 6], [6, 2], [4, 14], [5, 10], [6, 6],
  [7, 2], [5, 14], [6, 10], [7, 6],
];

// Ground states that break the Madelung order (half-full and full d shells, the early lanthanides and actinides
// taking a d electron, lawrencium's 7p electron), by shell.
const EXCEPTIONS: Record<number, number[]> = {
  24: [2, 8, 13, 1], // Cr 3d5 4s1
  29: [2, 8, 18, 1], // Cu 3d10 4s1
  41: [2, 8, 18, 12, 1], // Nb 4d4 5s1
  42: [2, 8, 18, 13, 1], // Mo 4d5 5s1
  44: [2, 8, 18, 15, 1], // Ru 4d7 5s1
  45: [2, 8, 18, 16, 1], // Rh 4d8 5s1
  46: [2, 8, 18, 18], // Pd 4d10
  47: [2, 8, 18, 18, 1], // Ag 4d10 5s1
  57: [2, 8, 18, 18, 9, 2], // La 5d1 6s2
  58: [2, 8, 18, 19, 9, 2], // Ce 4f1 5d1 6s2
  64: [2, 8, 18, 25, 9, 2], // Gd 4f7 5d1 6s2
  78: [2, 8, 18, 32, 17, 1], // Pt 5d9 6s1
  79: [2, 8, 18, 32, 18, 1], // Au 5d10 6s1
  89: [2, 8, 18, 32, 18, 9, 2], // Ac 6d1 7s2
  90: [2, 8, 18, 32, 18, 10, 2], // Th 6d2 7s2
  91: [2, 8, 18, 32, 20, 9, 2], // Pa 5f2 6d1 7s2
  92: [2, 8, 18, 32, 21, 9, 2], // U 5f3 6d1 7s2
  93: [2, 8, 18, 32, 22, 9, 2], // Np 5f4 6d1 7s2
  96: [2, 8, 18, 32, 25, 9, 2], // Cm 5f7 6d1 7s2
  103: [2, 8, 18, 32, 32, 8, 3], // Lr 5f14 7s2 7p1
};

function madelung(z: number): number[] {
  const shells: number[] = [];
  let left = z;
  for (const [n, cap] of FILL) {
    if (left <= 0) break;
    const k = Math.min(cap, left);
    shells[n - 1] = (shells[n - 1] ?? 0) + k;
    left -= k;
  }
  return Array.from(shells, (v) => v ?? 0);
}

/** Every element, index 0 is hydrogen. */
export const ELEMENTS: readonly Element[] = TABLE.map(([symbol, name, mass], i) => {
  const z = i + 1;
  return Object.freeze({ z, symbol, name, mass, shells: Object.freeze([...(EXCEPTIONS[z] ?? madelung(z))]) as number[] });
});

const BY_SYMBOL = new Map(ELEMENTS.map((e) => [e.symbol, e]));
const BY_NAME = new Map<string, Element>(ELEMENTS.map((e) => [e.name, e]));
for (const [alias, symbol] of [["aluminum", "Al"], ["sulphur", "S"], ["cesium", "Cs"], ["phosphorous", "P"]] as const) {
  BY_NAME.set(alias, BY_SYMBOL.get(symbol) as Element);
}

/** The element with this exact symbol ("Na"), or undefined. */
export function bySymbol(symbol: string): Element | undefined {
  return BY_SYMBOL.get(symbol);
}

/** The element for a symbol ("Na", "na"), a name ("sodium") or an atomic number (11, "11"); throws a helpful Error. */
export function findElement(v: unknown): Element {
  if (typeof v === "number" || (typeof v === "string" && /^\s*\d+\s*$/.test(v))) {
    const z = Number(v);
    const e = Number.isInteger(z) ? ELEMENTS[z - 1] : undefined;
    if (!e) throw new Error(`no element with atomic number ${String(v)}: use 1 (hydrogen) to 118 (oganesson)`);
    return e;
  }
  if (typeof v !== "string" || !v.trim()) {
    throw new Error("name the element: a symbol like 'Na', a name like 'sodium' or an atomic number like 11");
  }
  const s = v.trim();
  const exact = BY_SYMBOL.get(s) ?? BY_NAME.get(s.toLowerCase());
  if (exact) return exact;
  const loose = ELEMENTS.find((e) => e.symbol.toLowerCase() === s.toLowerCase());
  if (loose) return loose;
  const all = [...ELEMENTS.map((e) => e.symbol), ...BY_NAME.keys()];
  throw new Error(`unknown element "${s}": ${hint(s, all)}use a symbol like 'Na', a name like 'sodium' or an atomic number 1-118`);
}

/** The shells after the atom gains (charge < 0) or loses (charge > 0) electrons: lost from the outermost shell
 *  first (so iron loses its 4s electrons before 3d), gained into the outer shell until it holds 8 (2 for shell 1). */
export function ionShells(shells: readonly number[], charge: number): number[] {
  const s = [...shells];
  if (charge > 0) {
    let k = charge;
    while (k > 0 && s.length > 0) {
      const last = s.length - 1;
      const take = Math.min(k, s[last]);
      s[last] -= take;
      k -= take;
      if (s[last] === 0) s.pop();
    }
  } else {
    for (let k = -charge; k > 0; k--) {
      const last = s.length - 1;
      if (last < 0 || s[last] >= (last === 0 ? 2 : 8)) s.push(1);
      else s[last] += 1;
    }
  }
  return s;
}

/** "2+", "−", "3−" for a charge, "" for 0. */
export function chargeText(q: number): string {
  if (q === 0) return "";
  const n = Math.abs(q);
  return `${n === 1 ? "" : n}${q > 0 ? "+" : "−"}`;
}

/** What a list is called in error messages and hints. */
export const ELEMENT_NAMES: readonly string[] = [...BY_NAME.keys()];
