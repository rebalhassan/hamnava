// Chemical formulas and equations: "Ca(OH)2", "CuSO4·5H2O", "Cu^{2+}(aq)", "2H2 + O2 -> 2H2O", counted atom by atom.
import { hint } from "../../../nearest";
import { ELEMENTS, bySymbol } from "./elements";

/** Atoms of each element, in the order they first appear. */
export type Counts = Map<string, number>;

/** One term of an equation: `coef` × `formula`, with its charge and state symbol. */
export interface Term {
  coef: number;
  /** The coefficient as written ("2", "1/2"), "" when it was left out. */
  coefText: string;
  /** The formula as written, without coefficient, charge or state. */
  formula: string;
  charge: number;
  /** "s", "l", "g", "aq" or "". */
  state: string;
  /** Atoms in one formula unit. */
  atoms: Counts;
  electron: boolean;
}

export interface Equation {
  left: Term[];
  right: Term[];
  reversible: boolean;
  /** Atoms of each element on each side (coefficients applied), in order of first appearance. */
  tally: { element: string; left: number; right: number }[];
  charge: { left: number; right: number };
  balanced: boolean;
}

const SYMBOLS = ELEMENTS.map((e) => e.symbol);

/** The atoms in `formula`: element symbols with counts, nested (...) and [...] groups, and hydrate dots. */
export function parseFormula(formula: string): Counts {
  const s = formula.trim();
  if (!s) throw new Error("a formula is empty: write one like H2O or Ca(OH)2");
  let i = 0;
  const number = (): number => {
    const m = /^\d+/.exec(s.slice(i));
    if (!m) return 1;
    i += m[0].length;
    return Number(m[0]);
  };
  const add = (into: Counts, from: Counts, k: number): void => {
    for (const [el, n] of from) into.set(el, (into.get(el) ?? 0) + n * k);
  };
  const group = (close: string | null): Counts => {
    const out: Counts = new Map();
    while (i < s.length) {
      const ch = s[i];
      if (ch === "(" || ch === "[") {
        i += 1;
        const inner = group(ch === "(" ? ")" : "]");
        add(out, inner, number());
      } else if (ch === ")" || ch === "]") {
        if (ch !== close) throw new Error(`"${formula}" has an unmatched "${ch}"`);
        i += 1;
        return out;
      } else if (/[A-Z]/.test(ch)) {
        const m = /^[A-Z][a-z]?/.exec(s.slice(i)) as RegExpExecArray;
        // "Co" is cobalt, but "CO" is carbon and oxygen: take two letters only when they make an element.
        let sym = m[0];
        if (sym.length === 2 && !bySymbol(sym)) sym = sym[0];
        if (!bySymbol(sym)) throw new Error(`unknown element "${sym}" in "${formula}": ${hint(sym, SYMBOLS)}symbols start with a capital, like H2O or NaCl`);
        i += sym.length;
        add(out, new Map([[sym, 1]]), number());
      } else if (/[a-z]/.test(ch)) {
        const m = /^[a-z]+/.exec(s.slice(i)) as RegExpExecArray;
        const guess = m[0][0].toUpperCase() + m[0].slice(1, 2);
        throw new Error(`"${formula}": element symbols start with a capital letter (${bySymbol(guess) ? guess : m[0].toUpperCase()}), like H2O, not h2o`);
      } else if (ch === "·" || ch === "." || ch === "*" || ch === "•") {
        // A hydrate: CuSO4·5H2O, the number multiplies what follows the dot.
        if (close !== null) throw new Error(`"${formula}": a hydrate dot cannot sit inside brackets`);
        i += 1;
        const k = number();
        add(out, group(null), k);
        return out;
      } else {
        throw new Error(`"${formula}" has "${ch}" where an element, a number or a bracket should be`);
      }
    }
    if (close !== null) throw new Error(`"${formula}" is missing a closing "${close}"`);
    return out;
  };
  const out = group(null);
  if (out.size === 0) throw new Error(`"${formula}" has no elements`);
  return out;
}

/** A term as written: "2H2O(l)", "Cu^{2+}(aq)", "Na+", "1/2 O2", "e^-". */
export function parseTerm(raw: string): Term {
  let s = raw.trim();
  let state = "";
  const st = /\(\s*(s|l|g|aq)\s*\)$/i.exec(s);
  if (st) { state = st[1].toLowerCase(); s = s.slice(0, st.index).trim(); }
  let coefText = "";
  let coef = 1;
  const cm = /^(\d+\s*\/\s*\d+|\d*\.\d+|\d+)\s*/.exec(s);
  if (cm && cm[0].length < s.length) {
    coefText = cm[1].replace(/\s+/g, "");
    const [a, b] = coefText.split("/").map(Number);
    coef = b === undefined ? a : a / b;
    if (!(coef > 0) || !Number.isFinite(coef)) throw new Error(`"${raw}": a coefficient must be a positive number`);
    s = s.slice(cm[0].length);
  }
  let charge = 0;
  const q = /\^\s*\{?\s*(\d*)\s*([+-]|−)\s*\}?$/.exec(s) ?? /(?<=[A-Za-z)\]\d])(\d?)([+-]|−)$/.exec(s);
  if (q) {
    charge = (q[2] === "+" ? 1 : -1) * (q[1] ? Number(q[1]) : 1);
    s = s.slice(0, q.index).trim();
  }
  if (!s) throw new Error(`"${raw}" has no formula`);
  if (s === "e") {
    return { coef, coefText, formula: "e", charge: charge || -1, state, atoms: new Map(), electron: true };
  }
  return { coef, coefText, formula: s, charge, state, atoms: parseFormula(s), electron: false };
}

const ARROWS: [RegExp, boolean][] = [[/<=>|<->|⇌|⇄|↔/, true], [/->|→|⟶|=>|=/, false]];

/** Splits one side on its "+" signs, keeping the + of a charge ("Na+", "Cu^{2+}"). */
function terms(side: string, which: string): string[] {
  const out: string[] = [];
  let cur = "";
  let depth = 0;
  for (let i = 0; i < side.length; i++) {
    const ch = side[i];
    if (ch === "{") depth += 1;
    if (ch === "}") depth = Math.max(0, depth - 1);
    if (ch === "+" && depth === 0) {
      const before = cur.trimEnd();
      const after = side.slice(i + 1);
      // A + right after ^, or ending a term and followed by another +, is a charge.
      const isCharge = before.endsWith("^") || (cur === before && /^\s*\+/.test(after)) || (/[A-Za-z)\]\d]$/.test(cur) && /^\s*(\(\s*(aq|s|l|g)\s*\)\s*)?($|\+)/i.test(after));
      if (!isCharge) { out.push(cur); cur = ""; continue; }
    }
    cur += ch;
  }
  out.push(cur);
  const list = out.map((t) => t.trim());
  if (list.some((t) => !t)) throw new Error(`the ${which} side has an empty term: write it like '2H2 + O2 -> 2H2O'`);
  return list;
}

/** Parses "2H2 + O2 -> 2H2O" (also →, =, ⇌, <=>) and counts each element on both sides. */
export function parseEquation(text: string): Equation {
  if (typeof text !== "string" || !text.trim()) {
    throw new Error("reaction takes an equation as text, like kit.reaction('2H2 + O2 -> 2H2O')");
  }
  let found: { at: number; len: number; reversible: boolean } | null = null;
  for (const [re, reversible] of ARROWS) {
    const m = re.exec(text);
    if (m) { found = { at: m.index, len: m[0].length, reversible }; break; }
  }
  if (!found) throw new Error(`"${text}" has no arrow: write reactants -> products, like '2H2 + O2 -> 2H2O' (use <=> for reversible)`);
  const lhs = text.slice(0, found.at);
  const rhs = text.slice(found.at + found.len);
  if (/->|→|<=>|⇌|=/.test(rhs)) throw new Error(`"${text}" has more than one arrow: one equation per reaction`);
  if (!lhs.trim() || !rhs.trim()) throw new Error(`"${text}" needs reactants before the arrow and products after it`);
  const left = terms(lhs, "left").map(parseTerm);
  const right = terms(rhs, "right").map(parseTerm);
  if (left.length > 6 || right.length > 6) throw new Error("a reaction may have at most 6 terms on each side");
  const order: string[] = [];
  const sum = (side: Term[]): Counts => {
    const out: Counts = new Map();
    for (const t of side) {
      for (const [el, n] of t.atoms) {
        if (!order.includes(el)) order.push(el);
        out.set(el, (out.get(el) ?? 0) + n * t.coef);
      }
    }
    return out;
  };
  const l = sum(left);
  const r = sum(right);
  const near = (a: number, b: number): boolean => Math.abs(a - b) < 1e-9;
  const tally = order.map((element) => ({ element, left: l.get(element) ?? 0, right: r.get(element) ?? 0 }));
  const charge = {
    left: left.reduce((s, t) => s + t.charge * t.coef, 0),
    right: right.reduce((s, t) => s + t.charge * t.coef, 0),
  };
  const balanced = tally.every((t) => near(t.left, t.right)) && near(charge.left, charge.right);
  return { left, right, reversible: found.reversible, tally, charge, balanced };
}

/** A formula in the kit's text markup: digits after an element or bracket as subscripts ("Ca(OH)_{2}"). */
export function formulaMarkup(formula: string, charge = 0): string {
  let out = "";
  for (let i = 0; i < formula.length; i++) {
    const ch = formula[i];
    if (/\d/.test(ch) && i > 0 && /[A-Za-z)\]]/.test(formula[i - 1])) {
      const m = /^\d+/.exec(formula.slice(i)) as RegExpExecArray;
      out += `_{${m[0]}}`;
      i += m[0].length - 1;
    } else {
      out += ch === "." || ch === "*" || ch === "•" ? "·" : ch;
    }
  }
  if (charge !== 0) {
    const n = Math.abs(charge);
    out += `^{${n === 1 ? "" : n}${charge > 0 ? "+" : "−"}}`;
  }
  return out;
}
