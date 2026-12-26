// A Bohr model of any element: the nucleus with its proton and neutron counts, and the electrons on their shells,
// read from the element table (elements.ts), so the shell occupancy is right for every element.
import type { Asset2d } from "../../asset";
import type { AssetCard } from "../../card";
import { type Kit, type Place, type Pt, type TextBox, COLORS, centre, clamp01, drawLabel, line, tint, union } from "../../../kit";
import { type Element, chargeText, findElement, ionShells } from "./elements";

export const card: AssetCard = {
  id: "atom",
  call: "kit.atom",
  mode: "2d",
  kind: "part",
  domain: "chemistry",
  summary: "Bohr model of any element: nucleus with proton and neutron counts, electrons on their shells; ions too.",
  aliases: ["bohr model", "atomic structure", "electron shells", "electron configuration", "electron arrangement", "valence electrons", "ion", "protons neutrons electrons", "element"],
  answers: [
    "how are the electrons arranged in a sodium atom",
    "what is inside an atom",
    "why does chlorine gain an electron to become an ion",
    "how many valence electrons does oxygen have",
  ],
  anchors: [
    { name: "nucleus", note: "the nucleus (protons and neutrons)" },
    { name: "protons", note: "the proton count in the nucleus" },
    { name: "neutrons", note: "the neutron count in the nucleus" },
    { name: "shell1", note: "the first (innermost) shell; shell2, shell3 ... up to shell7 for each shell drawn" },
    { name: "shell2", note: "the second shell" },
    { name: "shell3", note: "the third shell" },
    { name: "outer", note: "the outer (valence) shell" },
    { name: "valence", note: "one outer-shell (valence) electron" },
  ],
  params: [
    { name: "element", note: "symbol 'Na', name 'sodium' or atomic number 11 (1-118); 'Na+' or 'O2-' gives the ion" },
    { name: "charge", note: "ion charge: + removes outer electrons, - adds them", range: [-4, 4], default: "0" },
    { name: "valence", note: "true colours the outer-shell electrons copper", default: "false" },
    { name: "label", note: "false hides the symbol, name and shell counts under the atom", default: "true" },
    { name: "o", note: "place: {slot, at, span}" },
  ],
  facts: "Shell occupancy for all 118 elements from ground-state configurations (K 2,8,8,1; Fe 2,8,14,2; Cr 2,8,13,1; Cu 2,8,18,1). Neutrons = mass number of the most common isotope minus Z. Ions lose electrons from the outermost shell first.",
  example: "const na = kit.atom('Na', {valence: true}); kit.leader('1 valence electron', na + '.valence')",
};

type AtomOpts = Place & { charge?: number; valence?: boolean; label?: boolean };

// Common anion names; other ions are "<element> ion".
const ANIONS: Record<string, string> = {
  H: "hydride", F: "fluoride", Cl: "chloride", Br: "bromide", I: "iodide", O: "oxide", S: "sulfide", N: "nitride", P: "phosphide", Se: "selenide",
};

/** Reads `kit.atom('Na')`, `kit.atom(11, {...})`, `kit.atom({element: 'Na', ...})` and 'Na+' / 'O2-' ion strings. */
function read(which: unknown, more: unknown): { el: Element; o: AtomOpts; charge: number } {
  let o: AtomOpts = {};
  let v = which;
  if (which && typeof which === "object" && !Array.isArray(which)) {
    const w = which as Record<string, unknown>;
    v = w.element ?? w.symbol ?? w.name ?? w.z ?? w.number;
    o = { ...(w as AtomOpts) };
    if (v === undefined) throw new Error("atom needs an element: kit.atom('Na'), kit.atom('sodium') or kit.atom(11)");
  }
  if (typeof more === "number") o = { ...o, charge: more };
  else if (more && typeof more === "object" && !Array.isArray(more)) o = { ...o, ...(more as AtomOpts) };
  let ion = 0;
  if (typeof v === "string") {
    const m = /^\s*([A-Za-z]+)\s*(\d*)\s*([+-]|−)\s*$/.exec(v);
    if (m) { v = m[1]; ion = (m[3] === "+" ? 1 : -1) * (m[2] ? Number(m[2]) : 1); }
  }
  const el = findElement(v);
  let charge = o.charge === undefined ? ion : Number(o.charge);
  if (!Number.isFinite(charge)) throw new Error("charge must be a whole number from -4 to 4, like 1 for Na+ or -2 for O2-");
  charge = Math.round(Math.min(4, Math.max(-4, charge)));
  charge = Math.min(charge, el.z); // cannot lose more electrons than it has
  return { el, o, charge };
}

/** The angles of `count` electrons on a shell, evenly spread from the top; every other crowded shell is turned
 *  half a step so electrons on neighbouring shells do not line up. */
function electronAngles(count: number, shell: number): number[] {
  const step = (Math.PI * 2) / Math.max(count, 1);
  const turn = shell % 2 === 1 && count > 2 ? step / 2 : 0;
  return Array.from({ length: count }, (_, i) => -Math.PI / 2 + turn + i * step);
}

export function atom(kit: Kit, which?: unknown, more?: unknown): string {
  const { el, o, charge } = read(which, more);
  const shells = ionShells(el.shells, charge);
  const neutrons = el.mass - el.z;
  const label = o.label !== false;
  return kit.add("atom", [which, more], o, 1.2, (r) => {
    const n = shells.length;
    const labelH = label ? 46 : 0;
    const bracket = charge !== 0 ? 34 : 0;
    const R = Math.max(40, Math.min(250, Math.min(r.w / 2 - bracket - 4, (r.h - labelH) / 2 - Math.max(0, bracket - 18) - 4)));
    const [cx0, cy0] = centre(r);
    const cx = cx0;
    const cy = cy0 - labelH / 2;
    const rn = n === 0 ? Math.min(R, 56) : Math.max(34, R * (n <= 2 ? 0.3 : n <= 4 ? 0.22 : 0.17));
    const radii = shells.map((_, k) => rn + ((R - rn) * (k + 1)) / n);
    const ring = n > 0 ? (R - rn) / n : R;
    // Electrons as large as the most crowded shell allows.
    const crowd = Math.min(...shells.map((cnt, k) => (2 * Math.PI * radii[k]) / Math.max(cnt, 1)), Infinity);
    const er = Math.max(3.5, Math.min(10, ring * 0.26, crowd * 0.3));
    const electrons = shells.map((cnt, k) => electronAngles(cnt, k).map((a): Pt => [cx + radii[k] * Math.cos(a), cy + radii[k] * Math.sin(a)]));

    // Nucleus counts, sized to the nucleus.
    const texts: TextBox[] = [];
    const nucFill = tint(COLORS.red, 0.72);
    const size = Math.max(16, Math.min(26, rn * 0.5));
    const pText = kit.text(kit.measure, `${el.z} p^{+}`, cx, cy - size * 0.55, { size, weight: 700, color: COLORS.ink, on: nucFill, max: rn * 1.8 });
    const nText = kit.text(kit.measure, `${neutrons} n`, cx, cy + size * 0.6, { size, weight: 600, color: COLORS.ink, on: nucFill, max: rn * 1.8 });
    texts.push(pText, nText);

    // Symbol (with the ion's charge), name and shell counts under the atom.
    if (label) {
      const sym = charge !== 0 ? `${el.symbol}^{${chargeText(charge)}}` : el.symbol;
      const name = charge === 0 ? el.name : charge < 0 && ANIONS[el.symbol] ? `${ANIONS[el.symbol]} ion` : `${el.name} ion`;
      const counts = shells.length > 0 ? shells.join(",") : "no electrons";
      const y = cy + R + Math.max(0, bracket - 18) + 30;
      const parts = [
        kit.text(kit.measure, sym, 0, y, { size: 30, weight: 700, color: COLORS.ink, align: "left" }),
        kit.text(kit.measure, name, 0, y, { size: 26, weight: 600, color: COLORS.ink, align: "left" }),
        kit.text(kit.measure, counts, 0, y, { size: 26, weight: 600, color: COLORS.grey, align: "left" }),
      ];
      const gap = 14;
      let total = parts.reduce((s, t) => s + t.rect.w, 0) + gap * 2;
      if (total > r.w) {
        // Too wide for the slot: drop the name, keep symbol and counts.
        parts.splice(1, 1);
        total = parts.reduce((s, t) => s + t.rect.w, 0) + gap;
        if (total > r.w) parts[parts.length - 1].tooLong = true;
      }
      let x = cx - total / 2;
      for (const t of parts) { t.rect.x = x; x += t.rect.w + gap; }
      texts.push(...parts);
    }

    // Ion: square brackets round the atom and the charge at the top right.
    let chargeBox: TextBox | null = null;
    const bx = R + 14;
    if (charge !== 0) {
      chargeBox = kit.text(kit.measure, chargeText(charge), cx + bx + 6, cy - bx + 4, { size: 30, weight: 700, color: COLORS.ink, align: "left" });
      texts.push(chargeBox);
    }

    // Anchors: on the rings between electrons, toward the upper right; the valence electron nearest that way.
    const anchors: Record<string, Pt> = { nucleus: [cx, cy], protons: centre(pText.rect), neutrons: centre(nText.rect) };
    const want = -Math.PI / 4;
    // Each shell's anchor: on its ring toward the upper right, nudged off any electron there.
    shells.forEach((cnt, k) => {
      const angs = electronAngles(cnt, k);
      const clear = (a: number): boolean => angs.every((e) => Math.abs(Math.atan2(Math.sin(a - e), Math.cos(a - e))) * radii[k] > er * 2.2);
      const tries = Array.from({ length: 37 }, (_, i) => want + (i % 2 === 0 ? 1 : -1) * Math.ceil(i / 2) * (Math.PI / 72));
      const a = tries.find(clear) ?? want;
      anchors[`shell${k + 1}`] = [cx + radii[k] * Math.cos(a), cy + radii[k] * Math.sin(a)];
    });
    if (n > 0) {
      anchors.outer = anchors[`shell${n}`];
      const outerAngs = electronAngles(shells[n - 1], n - 1);
      const near = (a: number): number => Math.abs(Math.atan2(Math.sin(a + Math.PI / 6), Math.cos(a + Math.PI / 6)));
      const i = outerAngs.reduce((b, a, j) => (near(a) < near(outerAngs[b]) ? j : b), 0);
      anchors.valence = electrons[n - 1][i];
    }

    const hull: Pt[] = Array.from({ length: 24 }, (_, i): Pt => {
      const a = (i / 24) * Math.PI * 2;
      const rr = (R + er + 2) / Math.cos(Math.PI / 24);
      return [cx + rr * Math.cos(a), cy + rr * Math.sin(a)];
    });
    const disc = { x: cx - R - er, y: cy - R - er, w: 2 * (R + er), h: 2 * (R + er) };
    const box = charge !== 0 ? { x: cx - bx, y: cy - bx, w: 2 * bx, h: 2 * bx } : disc;
    const inner = COLORS.blue;
    const outerColor = o.valence ? COLORS.copper : COLORS.blue;
    return {
      bounds: union([box, disc, ...texts.map((t) => t.rect)]), texts, hull, anchors,
      draw: (c, p) => {
        // Nucleus first, then each shell in turn from the inside out, then its electrons.
        const nucP = clamp01(p * 4);
        c.fillStyle = nucFill;
        c.strokeStyle = tint(COLORS.red, 0.2);
        c.lineWidth = 2.5;
        c.beginPath();
        c.arc(cx, cy, rn * nucP, 0, Math.PI * 2);
        c.fill();
        c.stroke();
        drawLabel(c, pText, nucP);
        drawLabel(c, nText, nucP);
        shells.forEach((_, k) => {
          const sp = clamp01((p - 0.15 - (k * 0.6) / Math.max(n, 1)) * 3);
          if (sp <= 0) return;
          c.strokeStyle = COLORS.rule;
          c.lineWidth = 2.5;
          c.beginPath();
          c.arc(cx, cy, radii[k], -Math.PI / 2, -Math.PI / 2 + Math.PI * 2 * sp);
          c.stroke();
          const color = k === n - 1 ? outerColor : inner;
          electrons[k].forEach(([x, y], i) => {
            if (sp < (i + 1) / electrons[k].length) return;
            c.fillStyle = color;
            c.beginPath();
            c.arc(x, y, er, 0, Math.PI * 2);
            c.fill();
          });
        });
        if (charge !== 0) {
          const a = clamp01(p * 2 - 1);
          const t = 14;
          line(c, [[cx - bx + t, cy - bx], [cx - bx, cy - bx], [cx - bx, cy + bx], [cx - bx + t, cy + bx]], tint(COLORS.ink, 1 - a), 3);
          line(c, [[cx + bx - t, cy - bx], [cx + bx, cy - bx], [cx + bx, cy + bx], [cx + bx - t, cy + bx]], tint(COLORS.ink, 1 - a), 3);
          if (chargeBox) drawLabel(c, chargeBox, a);
        }
        for (const t of texts) if (t !== pText && t !== nText && t !== chargeBox) drawLabel(c, t, clamp01(p * 2 - 1));
      },
    };
  }, "full");
}

export const asset: Asset2d = {
  card,
  build: atom,
  gallery: [
    "kit.atom('H')",
    "const fe = kit.atom(26, {valence: true}); kit.leader('3d electrons fill the third shell', fe + '.shell3'); kit.leader('2 outer electrons', fe + '.valence')",
    "kit.atom('Na', {slot: 'left', charge: 1}); kit.atom('Cl', {slot: 'right', charge: -1})",
    "const og = kit.atom('oganesson'); kit.leader('118 protons', og + '.protons')",
    "const o = kit.atom('O', {slot: 'left-half', valence: true}); kit.leader('6 valence electrons', o + '.valence'); kit.leader('2 inner electrons', o + '.shell1'); kit.leader('nucleus', o + '.nucleus')",
  ],
};
