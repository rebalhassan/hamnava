// A chemical equation set in type: coefficients, formulas with subscripts, state symbols, the arrow (or ⇌), and
// whether it balances, counted atom by atom, so an unbalanced equation is shown as such, never silently.
import type { Asset2d } from "../../asset";
import type { AssetCard } from "../../card";
import { type Kit, type Place, type Pt, type TextBox, COLORS, arrowLine, centre, clamp01, corners, drawLabel, line, union } from "../../../kit";
import { type Equation, type Term, formulaMarkup, parseEquation } from "./formula";

export const card: AssetCard = {
  id: "reaction",
  call: "kit.reaction",
  mode: "2d",
  kind: "part",
  domain: "chemistry",
  summary: "A chemical equation, reactants → products with coefficients and states, checked atom by atom for balance.",
  aliases: ["chemical equation", "balanced equation", "balancing equations", "word equation", "reactants and products", "chemical reaction", "reversible reaction", "combustion", "neutralisation"],
  answers: [
    "what happens when hydrogen burns in oxygen",
    "how do I balance a chemical equation",
    "what is made when an acid reacts with a base",
    "why must atoms be the same on both sides of an equation",
  ],
  anchors: [
    { name: "reactant1", note: "the first reactant (reactant2, reactant3 ... for the others)" },
    { name: "reactant2", note: "the second reactant" },
    { name: "product1", note: "the first product (product2 ... for the others)" },
    { name: "arrow", note: "the reaction arrow" },
    { name: "status", note: "the balanced / not balanced line" },
  ],
  params: [
    { name: "equation", note: "text like '2H2 + O2 -> 2H2O'; states (s) (l) (g) (aq); ions as Cu^{2+} or Na+; <=> for reversible" },
    { name: "label", note: "text above the arrow: 'heat', 'catalyst', 'light'" },
    { name: "below", note: "text under the arrow, like 'ΔH = −286 kJ/mol'" },
    { name: "tally", note: "true counts each element on both sides under the equation", default: "false" },
    { name: "o", note: "place: {slot, at, span}" },
  ],
  facts: "Parses formulas with brackets and hydrates (Ca(OH)2, CuSO4·5H2O) and counts atoms per element times coefficient on each side; also checks charge. An unbalanced equation is drawn with a red 'not balanced' line naming the elements that differ.",
  example: "const r = kit.reaction('2H2(g) + O2(g) -> 2H2O(l)', {tally: true}); kit.leader('coefficient: 2 molecules', r + '.reactant1')",
};

type ReactionOpts = Place & { label?: string; below?: string; tally?: boolean };

function read(which: unknown, more: unknown): { text: string; o: ReactionOpts } {
  let o: ReactionOpts = {};
  let v = which;
  if (which && typeof which === "object" && !Array.isArray(which)) {
    const w = which as Record<string, unknown>;
    v = w.equation ?? w.reaction ?? w.text;
    o = { ...(w as ReactionOpts) };
  }
  if (more && typeof more === "object" && !Array.isArray(more)) o = { ...o, ...(more as ReactionOpts) };
  if (typeof v !== "string") throw new Error("reaction takes an equation as text, like kit.reaction('2H2 + O2 -> 2H2O')");
  for (const k of ["label", "below"] as const) {
    if (o[k] !== undefined && typeof o[k] !== "string") throw new Error(`${k} must be short text, like 'heat'`);
  }
  return { text: v, o };
}

const fmt = (n: number): string => (Number.isInteger(n) ? String(n) : n.toFixed(2).replace(/0+$/, ""));

/** Words for what does not balance: "O 2 left, 1 right". */
function mismatch(eq: Equation): string {
  const off = eq.tally.filter((t) => Math.abs(t.left - t.right) > 1e-9).map((t) => `${t.element} ${fmt(t.left)} left, ${fmt(t.right)} right`);
  if (Math.abs(eq.charge.left - eq.charge.right) > 1e-9) off.push(`charge ${fmt(eq.charge.left)} left, ${fmt(eq.charge.right)} right`);
  return off.length > 2 ? `${off.slice(0, 2).join("; ")}; ...` : off.join("; ");
}

export function reaction(kit: Kit, which?: unknown, more?: unknown): string {
  const { text, o } = read(which, more);
  const eq = parseEquation(text);
  const above = o.label?.trim().slice(0, 30) ?? "";
  const below = o.below?.trim().slice(0, 30) ?? "";
  const tally = o.tally === true;
  return kit.add("reaction", [which, more], o, 1.0, (r) => {
    const [cx, cy] = centre(r);
    type Piece = { t: TextBox; role: "coef" | "formula" | "state" | "plus" | "arrow"; term?: string; gapAfter: number };
    // Sets the whole equation at size `S`, left to right from x = 0; the arrow is a gap the drawing fills.
    const set = (S: number): { pieces: Piece[]; width: number; arrowW: number } => {
      const pieces: Piece[] = [];
      const small = Math.max(16, Math.round(S * 0.6));
      const arrowLabel = Math.max(16, Math.round(S * 0.55));
      const labW = Math.max(...[above, below].map((s) => (s ? kit.text(kit.measure, s, 0, 0, { size: arrowLabel, weight: 600 }).rect.w : 0)));
      const arrowW = Math.max(S * 2.2, labW + 24);
      const side = (terms: Term[], name: string): void => {
        terms.forEach((term, i) => {
          if (i > 0) pieces.push({ t: kit.text(kit.measure, "+", 0, 0, { size: S, weight: 600, color: COLORS.grey, align: "left" }), role: "plus", gapAfter: S * 0.3 });
          if (term.coefText) pieces.push({ t: kit.text(kit.measure, term.coefText, 0, 0, { size: S, weight: 700, color: COLORS.copper, align: "left" }), role: "coef", term: `${name}${i + 1}`, gapAfter: S * 0.06 });
          const f = term.electron ? `e^{−}` : formulaMarkup(term.formula, term.charge);
          pieces.push({ t: kit.text(kit.measure, f, 0, 0, { size: S, weight: 600, color: COLORS.ink, align: "left" }), role: "formula", term: `${name}${i + 1}`, gapAfter: S * 0.3 });
          if (term.state) {
            const last = pieces[pieces.length - 1];
            last.gapAfter = S * 0.06;
            pieces.push({ t: kit.text(kit.measure, `(${term.state})`, 0, 0, { size: small, weight: 600, color: COLORS.grey, align: "left" }), role: "state", gapAfter: S * 0.3 });
          }
        });
      };
      side(eq.left, "reactant");
      pieces[pieces.length - 1].gapAfter = S * 0.4;
      pieces.push({ t: kit.text(kit.measure, "", 0, 0, { size: S, weight: 600, align: "left" }), role: "arrow", gapAfter: S * 0.4 });
      pieces[pieces.length - 1].t.rect.w = arrowW;
      side(eq.right, "product");
      pieces[pieces.length - 1].gapAfter = 0;
      const width = pieces.reduce((w, p) => w + p.t.rect.w + p.gapAfter, 0);
      return { pieces, width, arrowW };
    };
    // One line if it fits at a readable size, else reactants and arrow on the first line and products under them.
    const room = r.w - 16;
    const widthOf = (ps: Piece[]): number => ps.reduce((w, p, i) => w + p.t.rect.w + (i < ps.length - 1 ? p.gapAfter : 0), 0);
    const split = (ps: Piece[]): Piece[][] => {
      const k = ps.findIndex((p) => p.role === "arrow");
      return [ps.slice(0, k + 1), ps.slice(k + 1)];
    };
    let S = 54;
    let laid = set(S);
    while (laid.width > room && S > 24) { S -= 2; laid = set(S); }
    let lines = [laid.pieces];
    if (laid.width > room) {
      S = 54;
      laid = set(S);
      while (Math.max(...split(laid.pieces).map(widthOf)) > room && S > 18) { S -= 2; laid = set(S); }
      lines = split(laid.pieces);
    }
    const tooWide = lines.some((ps) => widthOf(ps) > room);

    // Rows: [label] equation [below] / status / [tally], centred as a block in the rect.
    const arrowLabel = Math.max(16, Math.round(S * 0.55));
    const rowEq = S * 1.3;
    const aboveH = above ? arrowLabel * 1.3 + 4 : 0;
    const belowH = below ? arrowLabel * 1.3 + 4 : 0;
    const statusH = 40;
    // The tally: one row of counts under each side, or, when the two rows would collide, one above the other
    // with the side named.
    const tallyRows = (["left", "right"] as const).map((key) => eq.tally.map((t) => {
      const ok = Math.abs(t.left - t.right) < 1e-9;
      return kit.text(kit.measure, `${t.element} ${fmt(t[key])}`, 0, 0, { size: 22, weight: 700, color: ok ? COLORS.green : COLORS.red, align: "left" });
    }));
    const rowW = (items: TextBox[]): number => items.reduce((w, t) => w + t.rect.w, 0) + 18 * Math.max(0, items.length - 1);
    const span = (xs: number[]): number => (xs.length ? (Math.min(...xs) + Math.max(...xs)) / 2 : cx);
    const sideBySide = rowW(tallyRows[0]) + rowW(tallyRows[1]) + 60 < r.w;
    const tallyH = tally ? (sideBySide ? 38 : 70) : 0;
    const blockH = aboveH + rowEq * lines.length + belowH + statusH + tallyH;
    const top = cy - blockH / 2;
    const eqY = top + aboveH + rowEq / 2;

    const texts: TextBox[] = [];
    const anchors: Record<string, Pt> = {};
    let arrowSpan: [number, number] = [0, 0];
    const sides: Record<"reactant" | "product", number[]> = { reactant: [], product: [] };
    // The second line sits under the text below the arrow.
    const lineY = [eqY, eqY + rowEq + belowH];
    for (const [k, ps] of lines.entries()) {
     let x = cx - widthOf(ps) / 2;
     for (const p of ps) {
      const cyPiece = (p.role === "state" ? S * 0.18 : 0) + lineY[k];
      p.t.rect.x = x;
      p.t.rect.y = cyPiece - p.t.size * 0.62;
      if (p.role === "arrow") arrowSpan = [x, x + p.t.rect.w];
      else {
        if (tooWide) p.t.tooLong = true;
        texts.push(p.t);
      }
      if (p.role === "formula" && p.term) anchors[p.term] = centre(p.t.rect);
      if (p.role !== "arrow") (arrowSpan[1] === 0 ? sides.reactant : sides.product).push(x, x + p.t.rect.w);
      x += p.t.rect.w + p.gapAfter;
     }
    }
    const [ax0, ax1] = arrowSpan;
    anchors.arrow = [(ax0 + ax1) / 2, eqY];
    const extra: TextBox[] = [];
    if (above) extra.push(kit.text(kit.measure, above, (ax0 + ax1) / 2, eqY - rowEq / 2 - arrowLabel * 0.4, { size: arrowLabel, weight: 600, color: COLORS.ink }));
    if (below) extra.push(kit.text(kit.measure, below, (ax0 + ax1) / 2, eqY + rowEq / 2 + arrowLabel * 0.45, { size: arrowLabel, weight: 600, color: COLORS.ink }));

    // Balanced or not, in words; then the per-element tally under each side.
    const statusY = top + aboveH + rowEq * lines.length + belowH + statusH / 2 + 4;
    // The longest wording that fits: counts per element, else just the elements that differ.
    const off = eq.tally.filter((t) => Math.abs(t.left - t.right) > 1e-9).map((t) => t.element);
    if (Math.abs(eq.charge.left - eq.charge.right) > 1e-9) off.push("charge");
    const wordings = eq.balanced
      ? ["balanced: same atoms on both sides", "balanced"]
      : [`not balanced: ${mismatch(eq)}`, `not balanced: ${off.join(", ")} differ`, "not balanced"];
    const statusAt = (w: string): TextBox => kit.text(kit.measure, w, cx, statusY, { size: 24, weight: 700, color: eq.balanced ? COLORS.green : COLORS.red, max: r.w - 8 });
    const status = wordings.map(statusAt).find((t) => !t.tooLong) ?? statusAt(wordings[wordings.length - 1]);
    extra.push(status);
    anchors.status = centre(status.rect);
    if (tally) {
      const ty = statusY + statusH / 2 + 19;
      const place = (items: TextBox[], centreX: number, y: number): void => {
        const w = rowW(items);
        let tx = Math.max(r.x + 4, Math.min(centreX - w / 2, r.x + r.w - 4 - w));
        for (const t of items) { t.rect.x = tx; t.rect.y = y - t.size * 0.62; tx += t.rect.w + 18; }
      };
      place(tallyRows[0], span(sides.reactant), ty);
      place(tallyRows[1], span(sides.product), ty);
      const [l, rr] = tallyRows.map((row) => union(row.map((t) => t.rect)));
      if (l.x + l.w + 24 > rr.x) {
        // Too close side by side: reactants' counts over products', each row named.
        tallyRows.forEach((row, k) => {
          row.unshift(kit.text(kit.measure, k === 0 ? "left:" : "right:", 0, 0, { size: 22, weight: 600, color: COLORS.grey, align: "left" }));
          place(row, cx, ty + k * 32);
        });
      }
      extra.push(...tallyRows.flat());
    }
    texts.push(...extra);
    const eqBox = union(laid.pieces.map((p) => p.t.rect));
    const hull = corners({ x: eqBox.x - 6, y: eqBox.y - 4, w: eqBox.w + 12, h: eqBox.h + 8 });
    return {
      bounds: union(texts.map((t) => t.rect).concat([eqBox])), texts, hull, anchors,
      draw: (c, p) => {
        // Reactants, then the arrow grows, then products; status last.
        const n = laid.pieces.length;
        laid.pieces.forEach((piece, i) => {
          const at = clamp01((p * 1.4 - (i / n) * 0.8) * 3);
          if (piece.role === "arrow") {
            const a: Pt = [ax0 + 4, eqY];
            const b: Pt = [ax0 + 4 + (ax1 - ax0 - 8) * at, eqY];
            if (at <= 0) return;
            if (eq.reversible) {
              // Two half-arrows (⇌): forward on top, back underneath.
              const d = Math.max(5, S * 0.12);
              line(c, [[a[0], eqY - d], [b[0], eqY - d]], COLORS.ink, 3);
              if (at >= 1) line(c, [[ax1 - 4, eqY - d], [ax1 - 4 - S * 0.3, eqY - d - S * 0.2]], COLORS.ink, 3);
              line(c, [[ax1 - 4 - (ax1 - ax0 - 8) * at, eqY + d], [ax1 - 4, eqY + d]], COLORS.ink, 3);
              if (at >= 1) line(c, [[ax0 + 4, eqY + d], [ax0 + 4 + S * 0.3, eqY + d + S * 0.2]], COLORS.ink, 3);
            } else {
              arrowLine(c, [a, b], COLORS.ink, 3, Math.max(12, S * 0.32));
            }
            return;
          }
          drawLabel(c, piece.t, at);
        });
        for (const t of extra) drawLabel(c, t, clamp01((p - 0.7) / 0.3));
      },
    };
  }, "full");
}

export const asset: Asset2d = {
  card,
  build: reaction,
  gallery: [
    "const r = kit.reaction('H2 + O2 -> H2O', {tally: true}); kit.leader('only 1 O on the right', r + '.product1')",
    "kit.reaction('N2(g) + 3H2(g) <=> 2NH3(g)', {label: 'iron catalyst', below: 'ΔH = −92 kJ/mol'})",
    "kit.reaction('Ca(OH)2(aq) + 2HCl(aq) -> CaCl2(aq) + 2H2O(l)', {tally: true, slot: 'left'}); kit.reaction('Fe + O2 -> Fe2O3', {tally: true, slot: 'right'})",
    "kit.reaction('CH4 + 2O2 -> CO2 + 2H2O', {slot: 'left-half'}); kit.reaction('Cu^{2+}(aq) + 2e^- -> Cu(s)', {slot: 'right-half'})",
    "const r = kit.reaction('C6H12O6 + 6O2 -> 6CO2 + 6H2O', {label: 'respiration', tally: true}); kit.leader('glucose', r + '.reactant1'); kit.leader('carbon dioxide', r + '.product1'); kit.leader('atoms are conserved', r + '.status')",
  ],
};
