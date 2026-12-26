// A structural formula from the molecule table: every atom in its element's colour, single, double and triple
// bonds, optional lone pairs, in a flat drawing of the real shape (bent water, linear CO2, methane as a cross).
import type { Asset2d } from "../../asset";
import type { AssetCard } from "../../card";
import { type Kit, type Place, type Pt, type Rect, type TextBox, COLORS, PAPER, centre, clamp01, drawLabel, edgePoint, line, partial, tint, union } from "../../../kit";
import { hint } from "../../../nearest";
import { formulaMarkup } from "./formula";
import { GROUPS, MOLECULE_NAMES, MOLECULES, VALENCE_ELECTRONS, lookupMolecule } from "./molecules";
import { convexHull, elementColor, ringPts } from "./shapes";

export const card: AssetCard = {
  id: "molecule",
  call: "kit.molecule",
  mode: "2d",
  kind: "part",
  domain: "chemistry",
  summary: "Structural formula of a common molecule (water, CO2, methane, ethanol, benzene, glucose...) with its bonds.",
  aliases: ["structural formula", "displayed formula", "lewis structure", "chemical bonds", "covalent bond", "double bond", "lone pairs", "molecular shape", "compound"],
  answers: [
    "why is a water molecule bent",
    "what bonds hold carbon dioxide together",
    "what does an alcohol molecule look like",
    "how many bonds does carbon make",
  ],
  anchors: [
    { name: "O", note: "an atom by its symbol; numbered when there are several (C1, C2, H1, H2, ...)" },
    { name: "H1", note: "the first hydrogen" },
    { name: "H2", note: "the second hydrogen" },
    { name: "O-H1", note: "a bond, named by the atoms it joins (C1-C2, C-O, ...)" },
    { name: "O-H2", note: "the other O-H bond" },
    { name: "lonePair1", note: "a lone pair, with lonePairs: true (lonePair1, lonePair2, ... in atom order)" },
    { name: "center", note: "the middle of the molecule" },
  ],
  params: [
    { name: "name", note: `a name or formula: ${MOLECULE_NAMES.join(", ")}` },
    { name: "lonePairs", note: "true draws the lone pairs as dot pairs", default: "false" },
    { name: "label", note: "false hides the name and formula under it", default: "true" },
    { name: "o", note: "place: {slot, at, span}" },
  ],
  facts: "Bonds per atom: H 1, C 4, N 3, O 2, halogens 1 (N+ 4, O+ 3, O− 1). Water 104.5°, ammonia 107°, CO2 and ethyne linear, ethene and benzene 120°; tetrahedral carbon (109.5°) is drawn flat as a cross. Glucose is the α-D Haworth ring.",
  example: "const w = kit.molecule('water', {lonePairs: true}); kit.leader('lone pairs push the H atoms together', w + '.lonePair1')",
};

type MolOpts = Place & { lonePairs?: boolean; label?: boolean };

function read(which: unknown, more: unknown): { name: string; o: MolOpts } {
  let o: MolOpts = {};
  let v = which;
  if (which && typeof which === "object" && !Array.isArray(which)) {
    const w = which as Record<string, unknown>;
    v = w.name ?? w.molecule ?? w.formula;
    o = { ...(w as MolOpts) };
  }
  if (more && typeof more === "object" && !Array.isArray(more)) o = { ...o, ...(more as MolOpts) };
  if (typeof v !== "string" || !v.trim()) {
    throw new Error(`molecule takes a name or formula, like kit.molecule('water') or kit.molecule('CO2'): known molecules: ${MOLECULE_NAMES.join(", ")}`);
  }
  return { name: v, o };
}

/** Where the lone pairs of an atom go: spread through the widest gaps between its bonds. */
function pairAngles(bonds: number[], count: number): number[] {
  if (count <= 0) return [];
  if (bonds.length === 0) return Array.from({ length: count }, (_, i) => -Math.PI / 2 + (i * Math.PI * 2) / count);
  const sorted = [...bonds].map((a) => (a + Math.PI * 2) % (Math.PI * 2)).sort((a, b) => a - b);
  const gaps = sorted.map((a, i) => ({ from: a, size: (i + 1 < sorted.length ? sorted[i + 1] : sorted[0] + Math.PI * 2) - a, k: 0 }));
  for (let n = 0; n < count; n++) {
    const best = gaps.reduce((b, g) => (g.size / (g.k + 1) > b.size / (b.k + 1) + 1e-6 ? g : b), gaps[0]);
    best.k += 1;
  }
  return gaps.flatMap((g) => Array.from({ length: g.k }, (_, i) => g.from + (g.size * (i + 1)) / (g.k + 1)));
}

export function molecule(kit: Kit, which?: unknown, more?: unknown): string {
  const { name, o } = read(which, more);
  const m = lookupMolecule(name);
  if (!m) {
    const all = MOLECULES.flatMap((x) => [x.name, x.formula]);
    throw new Error(`unknown molecule "${name}": ${hint(name, all)}known molecules: ${MOLECULE_NAMES.join(", ")}`);
  }
  const label = o.label !== false;
  const pairs = o.lonePairs === true;
  // Anchor names: the symbol alone when there is one of it, else numbered (C1, C2).
  const total = new Map<string, number>();
  for (const a of m.atoms) total.set(a.el, (total.get(a.el) ?? 0) + 1);
  const seen = new Map<string, number>();
  const names = m.atoms.map((a) => {
    const k = (seen.get(a.el) ?? 0) + 1;
    seen.set(a.el, k);
    return (total.get(a.el) ?? 0) > 1 ? `${a.el}${k}` : a.el;
  });
  const order = m.bonds.reduce((s, b) => { s.set(b.a, (s.get(b.a) ?? 0) + b.order); s.set(b.b, (s.get(b.b) ?? 0) + b.order); return s; }, new Map<number, number>());
  const lone = m.atoms.map((a, i) => {
    const ve = VALENCE_ELECTRONS[a.el];
    if (ve === undefined || GROUPS[a.el]) return 0;
    return Math.max(0, (ve - (a.charge ?? 0) - (order.get(i) ?? 0) - (a.hidden ?? 0)) / 2);
  });

  return kit.add("molecule", [which, more], o, 1.0, (r) => {
    const xs = m.atoms.map((a) => a.x);
    const ys = m.atoms.map((a) => a.y);
    const [x0, x1, y0, y1] = [Math.min(...xs), Math.max(...xs), Math.min(...ys), Math.max(...ys)];
    const labelH = label ? 50 : 0;
    // Bond length grows to fill the slot, up to a classroom size; atoms grow with it.
    const pad = pairs ? 64 : 48;
    const s = Math.max(36, Math.min(240, (r.w - 2 * pad) / Math.max(x1 - x0, 0.01), (r.h - labelH - 2 * pad) / Math.max(y1 - y0, 0.01)));
    const rad = Math.max(15, Math.min(44, s * 0.2));
    const [cx, cy0] = centre(r);
    const cy = cy0 - labelH / 2;
    const P = m.atoms.map((a): Pt => [cx + (a.x - (x0 + x1) / 2) * s, cy - (a.y - (y0 + y1) / 2) * s]);

    const texts: TextBox[] = [];
    // Each atom: a light disc (a pill for a group) with its symbol.
    const shapes = m.atoms.map((a, i) => {
      const color = elementColor(a.el);
      const fill = tint(color, 0.86);
      const group = a.el.length > 2;
      const sym = kit.text(kit.measure, formulaMarkup(a.el), P[i][0], P[i][1], { size: Math.round(rad * (a.el.length > 1 ? 0.95 : 1.15)), weight: 700, color: a.el === "H" ? tint(COLORS.grey, -0.25) : color, on: fill });
      texts.push(sym);
      const w = group || a.el === "OH" ? Math.max(2 * rad, sym.rect.w + 22) : 2 * rad;
      const box: Rect = { x: P[i][0] - w / 2, y: P[i][1] - rad, w, h: 2 * rad };
      return { color, fill, sym, box, pill: w > 2 * rad + 0.5 };
    });
    const edge = (i: number, to: Pt): Pt => {
      const sh = shapes[i];
      if (sh.pill) return edgePoint(sh.box, to, 3);
      const [x, y] = P[i];
      const d = Math.hypot(to[0] - x, to[1] - y) || 1;
      return [x + ((to[0] - x) / d) * (rad + 3), y + ((to[1] - y) / d) * (rad + 3)];
    };
    const gap = Math.max(5, Math.min(8, s * 0.07));
    const bondLines = m.bonds.map((b) => {
      const [a, z] = [edge(b.a, P[b.b]), edge(b.b, P[b.a])];
      const len = Math.hypot(z[0] - a[0], z[1] - a[1]) || 1;
      const [nx, ny] = [-(z[1] - a[1]) / len, (z[0] - a[0]) / len];
      const offs = b.order === 1 ? [0] : b.order === 2 ? [-gap / 2, gap / 2] : [-gap, 0, gap];
      return { lines: offs.map((k): Pt[] => [[a[0] + nx * k, a[1] + ny * k], [z[0] + nx * k, z[1] + ny * k]]), width: b.bold ? 8 : 3, over: b.over === true };
    });
    // Formal charges at the atom's upper right.
    m.atoms.forEach((a, i) => {
      if (!a.charge) return;
      const t = kit.text(kit.measure, a.charge > 0 ? "+" : "−", shapes[i].box.x + shapes[i].box.w + 4, P[i][1] - rad, { size: 22, weight: 700, color: COLORS.ink, align: "left" });
      texts.push(t);
    });
    // Lone pairs: two dots just outside the atom, in the free directions.
    const dots: Pt[] = [];
    const pairSpots: Pt[] = [];
    if (pairs) {
      m.atoms.forEach((_, i) => {
        const dirs = m.bonds.filter((b) => b.a === i || b.b === i).map((b) => {
          const j = b.a === i ? b.b : b.a;
          return Math.atan2(P[j][1] - P[i][1], P[j][0] - P[i][0]);
        });
        for (const ang of pairAngles(dirs, lone[i])) {
          const [ux, uy] = [Math.cos(ang), Math.sin(ang)];
          const d = rad + 10;
          const [bx, by] = [P[i][0] + ux * d, P[i][1] + uy * d];
          dots.push([bx - uy * 5, by + ux * 5], [bx + uy * 5, by - ux * 5]);
          pairSpots.push([bx, by]);
        }
      });
    }
    if (label) {
      const y = Math.max(...shapes.map((sh) => sh.box.y + sh.box.h), ...dots.map((d) => d[1] + 4)) + 34;
      const nameT = kit.text(kit.measure, m.name, 0, y, { size: 26, weight: 600, color: COLORS.ink, align: "left" });
      const formT = kit.text(kit.measure, formulaMarkup(m.formula), 0, y, { size: 28, weight: 700, color: COLORS.grey, align: "left" });
      const w = nameT.rect.w + 16 + formT.rect.w;
      nameT.rect.x = cx - w / 2;
      formT.rect.x = nameT.rect.x + nameT.rect.w + 16;
      if (w > r.w) formT.tooLong = true;
      texts.push(nameT, formT);
    }

    const anchors: Record<string, Pt> = { center: [cx, cy] };
    names.forEach((n, i) => { anchors[n] = P[i]; });
    pairSpots.forEach((p, i) => { anchors[`lonePair${i + 1}`] = p; });
    m.bonds.forEach((b) => {
      const mid: Pt = [(P[b.a][0] + P[b.b][0]) / 2, (P[b.a][1] + P[b.b][1]) / 2];
      let k = `${names[b.a]}-${names[b.b]}`;
      if (k in anchors) k = `${k}b`;
      anchors[k] = mid;
    });
    const outline = shapes.flatMap((sh, i) => (sh.pill ? [[sh.box.x - 4, sh.box.y - 4], [sh.box.x + sh.box.w + 4, sh.box.y - 4], [sh.box.x + sh.box.w + 4, sh.box.y + sh.box.h + 4], [sh.box.x - 4, sh.box.y + sh.box.h + 4]] as Pt[] : ringPts(P[i][0], P[i][1], rad + 4)));
    const hull = convexHull([...outline, ...dots.flatMap(([x, y]) => ringPts(x, y, 12, 8))]);
    const boxes = shapes.map((sh) => sh.box).concat(texts.map((t) => t.rect), dots.map(([x, y]) => ({ x: x - 4, y: y - 4, w: 8, h: 8 })));
    return {
      bounds: union(boxes), texts, hull, anchors,
      draw: (c, p) => {
        // Atoms pop in first, then the bonds draw between them, then lone pairs and labels fade in.
        const ap = clamp01(p * 2.5);
        shapes.forEach((sh, i) => {
          c.globalAlpha = ap;
          c.fillStyle = sh.fill;
          c.strokeStyle = tint(sh.color, 0.35);
          c.lineWidth = 2;
          c.beginPath();
          if (sh.pill) c.roundRect(sh.box.x, sh.box.y, sh.box.w, sh.box.h, rad);
          else c.arc(P[i][0], P[i][1], rad, 0, Math.PI * 2);
          c.fill();
          c.stroke();
        });
        c.globalAlpha = 1;
        const bp = clamp01((p - 0.25) / 0.5);
        for (const b of bondLines) if (!b.over) for (const l of b.lines) line(c, partial(l, bp), COLORS.ink, b.width);
        // Bonds in front of the ring: a paper-coloured gap first, so the ring bond they cross reads as behind.
        for (const b of bondLines) {
          if (!b.over) continue;
          for (const l of b.lines) { line(c, partial(l, bp), PAPER, b.width + 8); line(c, partial(l, bp), COLORS.ink, b.width); }
        }
        const late = clamp01((p - 0.6) / 0.4);
        c.globalAlpha = late;
        c.fillStyle = COLORS.ink;
        for (const [x, y] of dots) { c.beginPath(); c.arc(x, y, 3.5, 0, Math.PI * 2); c.fill(); }
        c.globalAlpha = 1;
        for (const sh of shapes) drawLabel(c, sh.sym, ap);
        for (const t of texts) if (!shapes.some((sh) => sh.sym === t)) drawLabel(c, t, late);
      },
    };
  }, "full");
}

export const asset: Asset2d = {
  card,
  build: molecule,
  gallery: [
    "kit.molecule('CO2', {lonePairs: true, slot: 'left'}); kit.molecule('methane', {slot: 'center'}); kit.molecule('NH3', {lonePairs: true, slot: 'right'})",
    "const e = kit.molecule('ethanol'); kit.leader('hydroxyl group', e + '.O'); kit.leader('C-C single bond', e + '.C1-C2'); kit.leader('carbon makes 4 bonds', e + '.C1')",
    "const g = kit.molecule('glucose'); kit.leader('ring oxygen', g + '.O'); kit.leader('C1: OH down means alpha', g + '.OH1')",
    "kit.molecule('benzene', {slot: 'left-half'}); kit.molecule('acetic acid', {slot: 'right-half', lonePairs: true})",
    "kit.molecule('ozone', {lonePairs: true, slot: 'left'}); kit.molecule('ethyne', {slot: 'center'}); kit.molecule('sulfuric acid', {slot: 'right'})",
  ],
};
