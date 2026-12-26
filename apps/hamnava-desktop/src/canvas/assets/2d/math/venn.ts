// A Venn diagram of 2 or 3 sets: each item goes in the region its memberships put it in (worked out from the
// sets' own lists), regions named by an expression like A ∩ B or (A ∪ B)' are shaded, and a universal set box is
// drawn when there is anything outside the circles.
import type { Asset2d } from "../../asset";
import type { AssetCard } from "../../card";
import { type Kit, type Place, type Pt, type Rect, type TextBox, COLORS, PAPER, clamp01, corners, drawLabel, tint, union } from "../../../kit";
import { hint } from "../../../nearest";
import { options, pick, ring } from "./shared";

export const card: AssetCard = {
  id: "venn",
  call: "kit.venn",
  mode: "2d",
  kind: "part",
  domain: "math",
  summary: "A Venn diagram of 2 or 3 sets: items sorted into the right regions, a region like A ∩ B shaded, a universal set.",
  aliases: ["venn diagram", "sets", "intersection", "union", "overlap", "set notation", "compare and contrast", "complement"],
  answers: [
    "what is the difference between union and intersection",
    "what do cats and dogs have in common",
    "how do I shade A ∩ B' on a venn diagram",
    "sort these numbers into even and multiples of 3",
  ],
  anchors: [
    { name: "A", note: "the edge of circle A, on its outer side (B and C likewise)" },
    { name: "onlyA", note: "the part of A in no other set (onlyB, onlyC likewise)" },
    { name: "AB", note: "the overlap of A and B; with 3 sets also AC, BC, and ABC for the middle, in all three" },
    { name: "outside", note: "inside the universal box, in none of the sets" },
  ],
  params: [
    { name: "sets", note: "2 or 3 sets: names, or {name, items: [...]}; an item listed in two sets goes in their overlap" },
    { name: "outside", note: "items in none of the sets; draws the universal set box" },
    { name: "regions", note: "text for regions by anchor name instead of lists, like {onlyA: '12', AB: '5', outside: '3'}" },
    { name: "shade", note: "what to shade: 'A ∩ B', 'A ∪ B', 'A - B', \"A'\", '(A ∪ B)\\'', 'A ∩ B ∩ C'; set names work too" },
    { name: "universe", note: "true draws the universal set box; a string names it", default: "U, when there are outside items" },
  ],
  facts: "A ∩ B (and): in both. A ∪ B (or): in either or both. A − B: in A but not B. A' (complement): everything in U not in A. The regions of two sets are only A, only B, both, and neither; three sets make 8 regions.",
  example: "const v = kit.venn({sets: [{name: 'Even', items: [2, 4, 6, 8, 10]}, {name: 'Multiple of 3', items: [3, 6, 9]}], outside: [1, 5, 7], shade: 'A ∩ B'}); kit.leader('even and a multiple of 3', v + '.AB')",
};

const KEYS = ["sets", "outside", "neither", "regions", "counts", "shade", "highlight", "universe", "title"];
const LIKE = "{sets: [{name: 'Cats', items: ['purr']}, {name: 'Dogs', items: ['bark']}], shade: 'A ∩ B'}";
const LETTERS = ["A", "B", "C"];
const SET_COLORS = [COLORS.teal, COLORS.copper, COLORS.purple];
const MAX_ITEMS = 10;

/** The region an item in sets `mask` falls in: bit i set when it is in set i. 0 is outside every set. */
export type Mask = number;
/** The anchor name of a region: onlyA, AB, ABC, outside. */
export function regionName(mask: Mask, n: number): string {
  if (mask === 0) return "outside";
  const letters = LETTERS.slice(0, n).filter((_, i) => mask & (1 << i)).join("");
  return letters.length === 1 ? `only${letters}` : letters;
}
export function regionMask(name: string, n: number): Mask | null {
  for (let m = 0; m < 1 << n; m++) if (regionName(m, n) === name) return m;
  return null;
}

/** Which region each item goes in, from the lists of the sets it is in. Items keep the order they first appear. */
export function sortItems(sets: string[][], outside: string[] = []): Map<Mask, string[]> {
  const where = new Map<string, Mask>();
  sets.forEach((list, i) => {
    for (const item of list) where.set(item, (where.get(item) ?? 0) | (1 << i));
  });
  for (const item of outside) {
    if (where.has(item)) throw new Error(`"${item}" is listed in a set and in outside: an item outside is in none of the sets`);
    where.set(item, 0);
  }
  const out = new Map<Mask, string[]>();
  for (const [item, mask] of where) out.set(mask, [...(out.get(mask) ?? []), item]);
  return out;
}

/** The regions an expression covers. Sets by letter (A, B, C) or name; ∩ & and n; ∪ | or u; − - \ minus;
 *  ' or ᶜ after, or not/¬ before, for the complement; U for everything; brackets. */
export function shadeRegions(expr: string, names: string[]): Set<Mask> {
  const n = names.length;
  const lower = names.map((s) => s.toLowerCase());
  // Set names (longest first) become their letters, so 'Cats ∩ Dogs' reads as 'A ∩ B'.
  let src = String(expr).trim();
  const byLength = names.map((name, k) => ({ name, k })).filter((x) => x.name.length > 1).sort((x, y) => y.name.length - x.name.length);
  for (const { name, k } of byLength) {
    const esc = name.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
    src = src.replace(new RegExp(`(?<![A-Za-z0-9_])${esc}(?![A-Za-z0-9_])`, "gi"), ` ${LETTERS[k]} `);
  }
  const tokens = src.match(/[A-Za-z0-9_]+|∩|∪|∖|\\|−|-|&|\||'|’|ᶜ|¬|!|\(|\)|ξ|∅|\S/g) ?? [];
  const op = (t: string): string | null => {
    const k = t.toLowerCase();
    if (["∩", "&", "and", "n", "intersect"].includes(k)) return "and";
    if (["∪", "|", "or", "u", "union"].includes(k)) return "or";
    if (["−", "-", "\\", "∖", "minus"].includes(k)) return "minus";
    return null;
  };
  let pos = 0;
  const peek = (): string | undefined => tokens[pos];
  const fail = (): never => { throw new Error(`cannot read the shade "${expr}": write it like 'A ∩ B', 'A ∪ B', 'A - B', "A'" or "(A ∪ B)'"`); };
  type F = (m: Mask) => boolean;
  const atom = (): F => {
    const t = peek();
    if (t === undefined) return fail();
    pos++;
    let f: F;
    if (t === "(") {
      f = expr0();
      if (peek() !== ")") fail();
      pos++;
    } else if (t === "¬" || t === "!" || t.toLowerCase() === "not") {
      const g = atom();
      f = (m) => !g(m);
    } else {
      const k = t.toLowerCase();
      let idx = LETTERS.slice(0, n).map((l) => l.toLowerCase()).indexOf(k);
      if (idx < 0) idx = lower.indexOf(k);
      if (idx >= 0) { const bit = 1 << idx; f = (m) => (m & bit) !== 0; }
      else if (k === "u" || k === "universe" || k === "ξ" || k === "everything") f = () => true;
      else if (k === "none" || k === "neither" || k === "outside") f = (m) => m === 0;
      else if (k === "∅" || k === "empty") f = () => false;
      else throw new Error(`no set "${t}" in shade "${expr}": ${hint(t, [...LETTERS.slice(0, n), ...names])}use ${LETTERS.slice(0, n).join(", ")} or the set names ${names.join(", ")}`);
    }
    while (peek() === "'" || peek() === "’" || peek() === "ᶜ") { pos++; const g = f; f = (m) => !g(m); }
    return f;
  };
  const expr0 = (): F => {
    let f = atom();
    for (;;) {
      const t = peek();
      const o = t === undefined ? null : op(t);
      if (!o) return f;
      pos++;
      const g = atom();
      const h = f;
      f = o === "and" ? (m) => h(m) && g(m) : o === "or" ? (m) => h(m) || g(m) : (m) => h(m) && !g(m);
    }
  };
  // ∩ and ∪ read left to right, as most classes do; brackets settle anything else.
  const f = expr0();
  if (pos !== tokens.length) fail();
  const out = new Set<Mask>();
  for (let m = 0; m < 1 << n; m++) if (f(m)) out.add(m);
  return out;
}

interface Circle { c: Pt; r: number }

/** The circles for `n` sets inside `box`, as large as fit with room for names, overlapping like a textbook Venn. */
export function circles(n: number, box: Rect): Circle[] {
  if (n === 2) {
    const r = Math.min(box.w / 3.1, box.h / 2.05);
    const [cx, cy] = [box.x + box.w / 2, box.y + box.h / 2];
    return [{ c: [cx - r * 0.55, cy], r }, { c: [cx + r * 0.55, cy], r }];
  }
  // Centres on a triangle d from the middle: the picture spans 1.5d + 2r down and 2d·cos30° + 2r across.
  const r = Math.min(box.w / 2.7, box.h / (2 + 1.5 * 0.62));
  const d = r * 0.62;
  const [cx, cy] = [box.x + box.w / 2, box.y + box.h / 2 - d * 0.25];
  return [-150, -30, 90].map((deg) => ({ c: [cx + d * Math.cos((deg * Math.PI) / 180), cy + d * Math.sin((deg * Math.PI) / 180)] as Pt, r }));
}

/** The region a point is in (bit per circle), or -1 when it is outside the universe box. */
export function maskAt(p: Pt, cs: Circle[], universe: Rect | null): number {
  if (universe && (p[0] < universe.x || p[0] > universe.x + universe.w || p[1] < universe.y || p[1] > universe.y + universe.h)) return -1;
  return cs.reduce((m, ci, i) => (Math.hypot(p[0] - ci.c[0], p[1] - ci.c[1]) < ci.r ? m | (1 << i) : m), 0);
}
/** How far `p` is from the nearest edge of its region. */
function clearance(p: Pt, cs: Circle[], universe: Rect | null): number {
  let d = Math.min(...cs.map((ci) => Math.abs(Math.hypot(p[0] - ci.c[0], p[1] - ci.c[1]) - ci.r)));
  if (universe) d = Math.min(d, p[0] - universe.x, universe.x + universe.w - p[0], p[1] - universe.y, universe.y + universe.h - p[1]);
  return d;
}

interface SetIn { name: string; items: string[] }
function readSets(v: unknown): SetIn[] {
  if (!Array.isArray(v) || v.length < 2 || v.length > 3) {
    throw new Error(`sets must be a list of 2 or 3 sets: names like ['Cats', 'Dogs'], or {name, items}: like kit.venn(${LIKE})`);
  }
  return v.map((s, i) => {
    if (typeof s === "string" || typeof s === "number") return { name: String(s).slice(0, 30), items: [] };
    if (s && typeof s === "object" && !Array.isArray(s)) {
      const o = s as Record<string, unknown>;
      const name = pick(o, "name", "label", "title");
      const items = pick(o, "items", "members", "elements", "values");
      if (items !== undefined && !Array.isArray(items)) throw new Error(`set ${LETTERS[i]}'s items must be a list, like ['cat', 'dog']`);
      return { name: name === undefined ? LETTERS[i] : String(name).slice(0, 30), items: (items as unknown[] | undefined)?.map((x) => String(x)) ?? [] };
    }
    throw new Error(`each set is a name or {name, items}, like {name: 'Cats', items: ['purr']}`);
  });
}

export function venn(kit: Kit, raw: unknown = {}): string {
  // venn(['Cats', 'Dogs']) reads as the sets.
  if (Array.isArray(raw)) raw = { sets: raw };
  const o = options(raw, "kit.venn", KEYS, LIKE);
  const sets = readSets(o.sets);
  const n = sets.length;
  const names = sets.map((s) => s.name);
  const outsideRaw = pick(o, "outside", "neither");
  if (outsideRaw !== undefined && !Array.isArray(outsideRaw)) throw new Error("outside must be a list of items in none of the sets, like [1, 5, 7]");
  const outside = (outsideRaw as unknown[] | undefined)?.map(String) ?? [];
  const byRegion = sortItems(sets.map((s) => s.items), outside);
  const regionsRaw = pick(o, "regions", "counts");
  if (regionsRaw !== undefined) {
    if (!regionsRaw || typeof regionsRaw !== "object" || Array.isArray(regionsRaw)) throw new Error("regions maps region names to text, like {onlyA: '12', AB: '5', onlyB: '8', outside: '3'}");
    const all = Array.from({ length: 1 << n }, (_, m) => regionName(m, n));
    for (const [k, val] of Object.entries(regionsRaw)) {
      const m = regionMask(k, n);
      if (m === null) throw new Error(`no region "${k}" in a ${n}-set Venn: ${hint(k, all)}regions: ${all.join(", ")}`);
      byRegion.set(m, [...(byRegion.get(m) ?? []), ...(Array.isArray(val) ? val.map(String) : [String(val)])]);
    }
  }
  for (const [m, list] of byRegion) {
    if (list.length > MAX_ITEMS) throw new Error(`${list.length} items in region ${regionName(m, n)} is too many to read: show at most ${MAX_ITEMS}, or a count`);
  }
  const shadeRaw = pick(o, "shade", "highlight");
  let shaded = new Set<Mask>();
  let shadeText = "";
  if (shadeRaw !== undefined && shadeRaw !== null && shadeRaw !== false) {
    if (Array.isArray(shadeRaw)) {
      for (const k of shadeRaw.map(String)) {
        const m = regionMask(k, n);
        if (m === null) shadeRegions(k, names).forEach((x) => shaded.add(x));
        else shaded.add(m);
      }
    } else {
      shadeText = String(shadeRaw).trim();
      shaded = shadeRegions(shadeText, names);
    }
  }
  const uRaw = o.universe;
  const hasUniverse = uRaw === undefined ? (byRegion.get(0)?.length ?? 0) > 0 || shaded.has(0) : Boolean(uRaw);
  if (!hasUniverse && (byRegion.get(0)?.length ?? 0) > 0) throw new Error("items outside every set need the universal box: leave universe out or set it true");
  const uName = typeof uRaw === "string" && uRaw.trim() ? uRaw.trim().slice(0, 30) : "U";
  const place = o as Place;

  return kit.add("venn", [raw], place, 1.4, (r) => {
    const m = kit.measure;
    // The universe box fills the rect (less a line for the shade's name under it); the circles sit inside it.
    const caption = shadeText ? 44 : 0;
    const outsideItems = byRegion.get(0)?.length ?? 0;
    const frame: Rect = { x: r.x + 8, y: r.y + 6, w: r.w - 16, h: r.h - 12 - caption };
    // Keep the frame's shape near a textbook's (about 3:2), so the circles are not lost in a wide box.
    const aspect = n === 2 ? 1.75 : 1.45;
    if (frame.w > frame.h * aspect) { const w = frame.h * aspect; frame.x += (frame.w - w) / 2; frame.w = w; }
    else if (frame.h > frame.w / aspect * 1.05) { const h = frame.w / aspect; frame.y += (frame.h - h) / 2; frame.h = h; }
    const universe = hasUniverse ? frame : null;
    const inner: Rect = hasUniverse
      ? { x: frame.x + 30 + (outsideItems ? frame.w * 0.08 : 0), y: frame.y + 46, w: frame.w - 60 - (outsideItems ? frame.w * 0.16 : 0), h: frame.h - 64 }
      : { x: frame.x, y: frame.y + 40, w: frame.w, h: frame.h - 44 };
    const cs = circles(n, inner);
    const texts: TextBox[] = [];
    const taken: Rect[] = [];

    // Set names outside their circles: A up and left, B up and right, C below (or up, with two sets).
    const nameSpots: { at: Pt; align: "left" | "right" | "center" }[] = n === 2
      ? [{ at: [cs[0].c[0] - cs[0].r * 0.55, cs[0].c[1] - cs[0].r - 22], align: "center" }, { at: [cs[1].c[0] + cs[1].r * 0.55, cs[1].c[1] - cs[1].r - 22], align: "center" }]
      : [
        { at: [cs[0].c[0] - cs[0].r * 0.62, cs[0].c[1] - cs[0].r * 0.92 - 14], align: "center" },
        { at: [cs[1].c[0] + cs[1].r * 0.62, cs[1].c[1] - cs[1].r * 0.92 - 14], align: "center" },
        { at: [cs[2].c[0] + cs[2].r * 0.8, cs[2].c[1] + cs[2].r * 0.75], align: "left" },
      ];
    sets.forEach((s, i) => {
      const t = kit.text(m, s.name, nameSpots[i].at[0], nameSpots[i].at[1], { size: 28, weight: 700, color: SET_COLORS[i], align: nameSpots[i].align, max: r.w * 0.45 });
      texts.push(t);
      taken.push(t.rect);
    });
    let uText: TextBox | null = null;
    if (universe) {
      uText = kit.text(m, uName, universe.x + 14, universe.y + 24, { size: 28, weight: 700, color: COLORS.ink, align: "left" });
      texts.push(uText);
      taken.push(uText.rect);
    }

    // Every region's items, stacked in the roomiest spot that holds them all clear of the region's edges.
    const box = universe ?? { x: r.x, y: r.y, w: r.w, h: r.h };
    const samples: { p: Pt; mask: number; clear: number }[] = [];
    const step = Math.max(5, Math.min(box.w, box.h) / 90);
    for (let x = box.x + step / 2; x < box.x + box.w; x += step) {
      for (let y = box.y + step / 2; y < box.y + box.h; y += step) {
        const p: Pt = [x, y];
        const mask = maskAt(p, cs, universe);
        if (mask < 0 || (mask === 0 && !universe)) continue;
        samples.push({ p, mask, clear: clearance(p, cs, universe) });
      }
    }
    const fits = (rect: Rect, mask: number): boolean => {
      const pad = 5;
      for (let i = 0; i <= 4; i++) {
        for (let j = 0; j <= 2; j++) {
          const p: Pt = [rect.x - pad + ((rect.w + 2 * pad) * i) / 4, rect.y - pad + ((rect.h + 2 * pad) * j) / 2];
          if (maskAt(p, cs, universe) !== mask) return false;
        }
      }
      return !taken.some((t) => t.x < rect.x + rect.w && rect.x < t.x + t.w && t.y < rect.y + rect.h && rect.y < t.y + t.h);
    };
    const anchors: Record<string, Pt> = {};
    const itemTexts = new Map<Mask, TextBox[]>();
    for (let mask = 0; mask < 1 << n; mask++) {
      const here = samples.filter((s) => s.mask === mask).sort((a, b) => b.clear - a.clear);
      if (here.length === 0) continue;
      anchors[regionName(mask, n)] = here[0].p;
      const list = byRegion.get(mask) ?? [];
      if (list.length === 0) continue;
      let placed: TextBox[] | null = null;
      // Largest size first; one column, then two.
      for (let size = 28; size >= 16 && !placed; size -= 2) {
        for (const cols of list.length > 3 ? [1, 2] : [1]) {
          const rows = Math.ceil(list.length / cols);
          const lh = size * 1.22;
          const boxes = list.map((s) => kit.text(m, s, 0, 0, { size, weight: 600, color: COLORS.ink }));
          const colW = Math.max(...boxes.map((b) => b.rect.w)) + 14;
          const bw = colW * cols - 14;
          const bh = rows * lh;
          for (const s of here.slice(0, 400)) {
            if (s.clear * 2 < Math.min(bw, bh)) break;
            const rect: Rect = { x: s.p[0] - bw / 2, y: s.p[1] - bh / 2, w: bw, h: bh };
            if (!fits(rect, mask)) continue;
            placed = list.map((txt, k) => {
              const [col, row] = [Math.floor(k / rows), k % rows];
              return kit.text(m, txt, rect.x + col * colW + (colW - 14) / 2, rect.y + lh * (row + 0.5), { size, weight: 600, color: COLORS.ink });
            });
            break;
          }
          if (placed) break;
        }
      }
      if (!placed) {
        // Nowhere roomy enough: put them at the region's heart and let the kit's note say to shorten them.
        const s = here[0];
        placed = list.map((txt, k) => kit.text(m, txt, s.p[0], s.p[1] + (k - (list.length - 1) / 2) * 20, { size: 16, weight: 600, color: COLORS.ink }));
        for (const t of placed) t.tooLong = true;
      }
      for (const t of placed) taken.push(t.rect);
      // The region's anchor: the spot furthest from both its edges and its own items, so a leader ends on clear space.
      const away = (q: Pt): number => Math.min(...(placed as TextBox[]).map((t) => Math.hypot(
        Math.max(t.rect.x - q[0], 0, q[0] - t.rect.x - t.rect.w), Math.max(t.rect.y - q[1], 0, q[1] - t.rect.y - t.rect.h))));
      let best = here[0];
      let score = -1;
      for (const s of here) {
        const v = Math.min(s.clear, away(s.p));
        if (v > score) { score = v; best = s; }
      }
      anchors[regionName(mask, n)] = best.p;
      itemTexts.set(mask, placed);
      texts.push(...placed);
    }

    // The shade's expression under the picture at the left, in the shading's colour, leaving the middle free for notes.
    const shadeColor = tint(COLORS.gold, 0.45);
    if (shadeText) {
      const t = kit.text(m, `shaded: ${shadeText}`, box.x + 4, box.y + box.h + caption / 2 + 4, { size: 26, weight: 700, color: COLORS.gold, max: r.w, align: "left" });
      texts.push(t);
    }
    for (const [mask, list] of itemTexts) if (shaded.has(mask)) for (const t of list) t.on = shadeColor;

    // Anchors on each circle's outer edge, away from the others.
    const centre: Pt = [cs.reduce((s, ci) => s + ci.c[0], 0) / n, cs.reduce((s, ci) => s + ci.c[1], 0) / n];
    cs.forEach((ci, i) => {
      const [dx, dy] = [ci.c[0] - centre[0], ci.c[1] - centre[1]];
      const k = Math.hypot(dx, dy) || 1;
      anchors[LETTERS[i]] = [ci.c[0] + (dx / k) * ci.r, ci.c[1] + (dy / k) * ci.r];
    });

    // An open diagram: notes may sit in its empty space, clear of the circles and the universe box's edges.
    const strokes: Pt[][] = cs.map((ci) => { const pts = ring(ci.c[0], ci.c[1], ci.r, 72); return [...pts, pts[0]]; });
    if (universe) strokes.push([...corners(universe), [universe.x, universe.y]]);
    const bounds = union([...(universe ? [universe] : cs.map((ci) => ({ x: ci.c[0] - ci.r, y: ci.c[1] - ci.r, w: 2 * ci.r, h: 2 * ci.r }))), ...texts.map((t) => t.rect)]);

    return {
      bounds, texts, strokes, anchors,
      draw: (c, p) => {
        const show = (a: number, b: number): number => clamp01((p - a) / (b - a));
        const g = show(0, 0.4);
        if (universe) {
          c.globalAlpha = g;
          c.fillStyle = PAPER;
          c.fillRect(universe.x, universe.y, universe.w, universe.h);
          c.globalAlpha = 1;
        }
        // Each shaded region: clipped inside its circles and outside the rest.
        const sp = show(0.35, 0.7);
        if (sp > 0) {
          for (const mask of shaded) {
            c.save();
            const area = universe ?? bounds;
            c.beginPath();
            c.rect(area.x, area.y, area.w, area.h);
            c.clip();
            cs.forEach((ci, i) => {
              c.beginPath();
              if (mask & (1 << i)) {
                c.arc(ci.c[0], ci.c[1], ci.r, 0, Math.PI * 2);
                c.clip();
              } else {
                c.rect(area.x - 2, area.y - 2, area.w + 4, area.h + 4);
                c.arc(ci.c[0], ci.c[1], ci.r, 0, Math.PI * 2);
                c.clip("evenodd");
              }
            });
            c.globalAlpha = sp;
            c.fillStyle = shadeColor;
            c.fillRect(area.x, area.y, area.w, area.h);
            c.restore();
          }
        }
        cs.forEach((ci, i) => {
          const k = show(0.05 + i * 0.1, 0.4 + i * 0.1);
          if (k <= 0) return;
          c.beginPath();
          c.arc(ci.c[0], ci.c[1], ci.r, -Math.PI / 2, -Math.PI / 2 + Math.PI * 2 * k);
          c.strokeStyle = SET_COLORS[i];
          c.lineWidth = 4;
          c.stroke();
        });
        if (universe) {
          c.globalAlpha = g;
          c.strokeStyle = COLORS.ink;
          c.lineWidth = 3;
          c.strokeRect(universe.x, universe.y, universe.w, universe.h);
          c.globalAlpha = 1;
        }
        for (const t of texts) drawLabel(c, t, show(0.45, 1));
      },
    };
  }, "full");
}

export const asset: Asset2d = {
  card,
  build: venn,
  gallery: [
    "kit.venn({sets: ['A', 'B'], shade: \"A ∩ B'\"})",
    "kit.venn({sets: ['A', 'B', 'C'], shade: '(A ∩ B) ∪ C'})",
    "kit.venn({sets: [{name: 'Cats', items: ['purr', 'four legs', 'pets', 'climb trees']}, {name: 'Dogs', items: ['bark', 'four legs', 'pets', 'fetch']}], slot: 'left-half'})",
    "kit.venn({sets: ['Football', 'Tennis', 'Swimming'], regions: {onlyA: 8, onlyB: 5, onlyC: 6, AB: 3, AC: 2, BC: 4, ABC: 1, outside: 7}, shade: \"(A ∪ B ∪ C)'\"})",
    "const v = kit.venn({sets: ['Mammals', 'Can fly'], regions: {onlyA: 'dog', AB: 'bat', onlyB: 'eagle'}, slot: 'right-half'}); kit.leader('a mammal that flies', v + '.AB'); kit.leader('not a mammal', v + '.onlyB')",
  ],
};
