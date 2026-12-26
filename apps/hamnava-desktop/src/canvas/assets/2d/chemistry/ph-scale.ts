// The pH scale 0-14 in universal-indicator colours (red through green to purple), neutral 7 marked, the acidic
// and alkaline sides named, and markers for everyday substances at their real approximate pH.
import type { Asset2d } from "../../asset";
import type { AssetCard } from "../../card";
import { type Kit, type Place, type Pt, type Rect, type TextBox, COLORS, PAPER, arrowLine, centre, clamp01, contrast, corners, crosses, drawLabel, line, poly, union } from "../../../kit";
import { hint } from "../../../nearest";
import { camelName } from "./shapes";

/** Universal indicator colour at each whole pH, 0 to 14. */
export const INDICATOR = [
  "#c8102e", "#e0392b", "#ee6a2a", "#f39a2c", "#f7c331", "#efdf4a", "#bfd64a", "#5fb846",
  "#2f9d6a", "#2a86a6", "#2f5fa7", "#3b4b9e", "#55409a", "#6a3592", "#57286f",
] as const;

/** Everyday substances and their approximate pH. */
export const SUBSTANCES: readonly { name: string; ph: number; aliases: string[] }[] = [
  { name: "battery acid", ph: 0.5, aliases: ["sulfuric acid", "car battery acid"] },
  { name: "stomach acid", ph: 1.5, aliases: ["gastric acid", "stomach"] },
  { name: "lemon juice", ph: 2, aliases: ["lemon", "lime juice"] },
  { name: "cola", ph: 2.5, aliases: ["soda", "coke", "fizzy drink", "soft drink"] },
  { name: "vinegar", ph: 2.9, aliases: ["acetic acid"] },
  { name: "orange juice", ph: 3.5, aliases: ["orange", "apple juice"] },
  { name: "tomato juice", ph: 4.2, aliases: ["tomato"] },
  { name: "acid rain", ph: 4.3, aliases: [] },
  { name: "black coffee", ph: 5, aliases: ["coffee"] },
  { name: "rain", ph: 5.6, aliases: ["rainwater", "normal rain", "clean rain"] },
  { name: "milk", ph: 6.6, aliases: ["cow's milk"] },
  { name: "pure water", ph: 7, aliases: ["water", "distilled water"] },
  { name: "blood", ph: 7.4, aliases: ["human blood"] },
  { name: "seawater", ph: 8.1, aliases: ["sea water", "ocean"] },
  { name: "baking soda", ph: 8.3, aliases: ["sodium bicarbonate", "bicarbonate of soda"] },
  { name: "milk of magnesia", ph: 10.5, aliases: ["antacid"] },
  { name: "ammonia", ph: 11.6, aliases: ["household ammonia", "ammonia cleaner"] },
  { name: "bleach", ph: 12.5, aliases: ["household bleach"] },
  { name: "drain cleaner", ph: 14, aliases: ["oven cleaner", "lye", "sodium hydroxide"] },
];
const DEFAULT_MARKERS = ["stomach acid", "lemon juice", "black coffee", "pure water", "blood", "baking soda", "ammonia", "bleach"];

export const card: AssetCard = {
  id: "ph-scale",
  call: "kit.phScale",
  mode: "2d",
  kind: "part",
  domain: "chemistry",
  summary: "The pH scale 0-14 in universal indicator colours, neutral 7 marked, with everyday substances placed on it.",
  aliases: ["ph", "acidity", "alkalinity", "acids and bases", "universal indicator", "litmus", "acidic", "alkaline", "basic"],
  answers: [
    "is lemon juice more acidic than coffee",
    "what does the pH number mean",
    "why is bleach dangerous to touch",
    "what colour does universal indicator turn",
  ],
  anchors: [
    { name: "ph0", note: "the pH 0 cell (ph0 to ph14 for each number)" },
    { name: "ph7", note: "the pH 7 cell" },
    { name: "ph14", note: "the pH 14 cell" },
    { name: "neutral", note: "pH 7, neutral" },
    { name: "acidic", note: "the acidic side (below 7)" },
    { name: "alkaline", note: "the alkaline (basic) side (above 7)" },
    { name: "lemonJuice", note: "each marker by its name in camelCase (bleach, pureWater, myLabel)" },
  ],
  params: [
    { name: "markers", note: `true for a common set, or a list of names and {ph, label}: ${SUBSTANCES.map((s) => s.name).join(", ")}` },
    { name: "o", note: "place: {slot, at, span}" },
  ],
  facts: "pH < 7 acidic, 7 neutral, > 7 alkaline (basic); each step is 10x in hydrogen-ion concentration. Approximate pH: stomach acid 1.5, lemon juice 2, vinegar 2.9, coffee 5, rain 5.6, milk 6.6, pure water 7, blood 7.4, seawater 8.1, baking soda 8.3, ammonia 11.6, bleach 12.5.",
  example: "const s = kit.phScale({markers: ['lemon juice', 'pure water', 'bleach']}); kit.leader('10x more acidic per step', s + '.acidic')",
};

type Marker = { ph: number; label: string };
type PhOpts = Place & { markers?: unknown };

const key = (s: string): string => s.toLowerCase().replace(/[^a-z]/g, "");
function substance(name: string): Marker {
  const k = key(name);
  const hit = SUBSTANCES.find((s) => key(s.name) === k || s.aliases.some((a) => key(a) === k));
  if (!hit) {
    const all = SUBSTANCES.flatMap((s) => [s.name, ...s.aliases]);
    throw new Error(`no pH known for "${name}": ${hint(name, all)}pass {ph: 5.5, label: '${name.slice(0, 20)}'} or one of ${SUBSTANCES.map((s) => s.name).join(", ")}`);
  }
  return { ph: hit.ph, label: hit.name };
}

function readMarkers(v: unknown): Marker[] {
  if (v === undefined || v === false || v === null) return [];
  if (v === true) return DEFAULT_MARKERS.map(substance);
  const list = Array.isArray(v) ? v : [v];
  if (list.length > 10) throw new Error("at most 10 markers fit on a pH scale");
  return list.map((m) => {
    if (typeof m === "string") return substance(m);
    if (m && typeof m === "object") {
      const o = m as Record<string, unknown>;
      const ph = Number(o.ph ?? o.pH ?? o.value);
      const label = [o.label, o.name, o.text].find((s) => typeof s === "string" && s.trim());
      if (typeof label === "string" && !Number.isFinite(ph)) return substance(label);
      if (!Number.isFinite(ph) || typeof label !== "string") throw new Error("a marker is a substance name like 'vinegar' or {ph: 5.5, label: 'skin'}");
      return { ph: Math.min(14, Math.max(0, ph)), label: label.trim().slice(0, 24) };
    }
    throw new Error("markers must be true, or a list of names like 'vinegar' and {ph: 5.5, label: 'skin'}");
  });
}

export function phScale(kit: Kit, a?: unknown, b?: unknown): string {
  let o: PhOpts = {};
  for (const v of [a, b]) {
    if (v === undefined || v === null) continue;
    if (Array.isArray(v) || typeof v === "boolean") o = { ...o, markers: v };
    else if (typeof v === "object") o = { ...o, ...(v as PhOpts) };
    else throw new Error("phScale takes options: kit.phScale({markers: ['lemon juice', 'bleach']}) or kit.phScale({markers: true})");
  }
  const markers = readMarkers(o.markers);
  return kit.add("phScale", [a, b], o, 1.0, (r) => {
    const barW = Math.min(r.w - 16, 1100);
    const cell = barW / 15;
    const barH = Math.max(36, Math.min(64, cell * 0.85));
    const x0 = r.x + (r.w - barW) / 2;
    const X = (ph: number): number => x0 + (ph + 0.5) * cell;
    const msize = Math.max(16, Math.min(24, cell * 0.36 + 6));
    // Markers: alternately above and below the bar (by pH), each lane in as few rows as fit, names spread apart
    // so they never overlap and joined to their spot by a thin line.
    type Lab = { m: Marker; x: number; t: TextBox; lane: 0 | 1; row: number };
    const labs: Lab[] = [...markers].sort((p, q) => p.ph - q.ph).map((m, i) => ({
      m, x: X(m.ph), lane: (i % 2) as 0 | 1, row: 0,
      t: kit.text(kit.measure, m.label, 0, 0, { size: msize, weight: 600, color: COLORS.ink, max: r.w - 8 }),
    }));
    const L = r.x + 4;
    const R = r.x + r.w - 4;
    const GAP = 14;
    /** Spreads one row's names left to right: each as near its spot as the others allow. */
    const spread = (row: Lab[]): boolean => {
      let groups = row.map((l) => ({ items: [l], w: l.t.rect.w, left: l.x - l.t.rect.w / 2 }));
      const at = (g: { w: number; left: number }): number => Math.max(L, Math.min(g.left, R - g.w));
      for (let merged = true; merged;) {
        merged = false;
        for (let i = 0; i + 1 < groups.length; i++) {
          const [a, b] = [groups[i], groups[i + 1]];
          if (at(a) + a.w + GAP > at(b)) {
            const items = [...a.items, ...b.items];
            let off = 0;
            const wants = items.map((l) => { const v = l.x - (off + l.t.rect.w / 2); off += l.t.rect.w + GAP; return v; });
            groups.splice(i, 2, { items, w: off - GAP, left: wants.reduce((s, v) => s + v, 0) / wants.length });
            merged = true;
            break;
          }
        }
      }
      let ok = true;
      for (const g of groups) {
        let x = at(g);
        if (g.w > R - L) ok = false;
        for (const l of g.items) { l.t.rect.x = x; x += l.t.rect.w + GAP; }
      }
      return ok;
    };
    const rowH = msize * 1.25 + 10;
    const STEM = 24;
    // Name rects relative to the bar: above the top edge (lane 0) or below the bottom edge (lane 1).
    const placeLane = (lane: 0 | 1, rows: number, barTop: number, barBottom: number): boolean => {
      const mine = labs.filter((l) => l.lane === lane);
      let ok = true;
      for (let k = 0; k < rows; k++) {
        const row = mine.filter((_, j) => j % rows === k);
        row.forEach((l) => { l.row = k; });
        if (!spread(row)) ok = false;
        for (const l of row) {
          const h = l.t.rect.h;
          l.t.rect.y = lane === 0 ? barTop - STEM - h - k * rowH : barBottom + STEM + k * rowH;
        }
      }
      // No line may run through another name in its lane.
      for (const l of mine) {
        const pts = stem(l, barTop, barBottom);
        if (mine.some((q) => q !== l && crosses(pts, q.t.rect, 0))) ok = false;
      }
      return ok;
    };
    const stem = (l: Lab, barTop: number, barBottom: number): Pt[] => {
      const cxT = l.t.rect.x + l.t.rect.w / 2;
      return l.lane === 0
        ? [[l.x, barTop - 12], [cxT, l.t.rect.y + l.t.rect.h + 2]]
        : [[l.x, barBottom + 12], [cxT, l.t.rect.y - 2]];
    };
    const laneRows = ([0, 1] as const).map((lane) => {
      if (!labs.some((l) => l.lane === lane)) return 0;
      return [1, 2, 3].find((k) => placeLane(lane, k, 0, 0)) ?? 3;
    });
    const aboveH = laneRows[0] ? STEM + laneRows[0] * rowH : 0;
    const underH = laneRows[1] ? STEM + laneRows[1] * rowH : 0;

    // Under the bar (and the lower markers): side names over arrows pointing out from 7, and "neutral" under 7.
    const side = Math.max(16, Math.min(26, cell * 0.36 + 4));
    const belowH = side * 1.3 * 2 + 30;
    const total = aboveH + barH + underH + belowH;
    const top = r.y + Math.max(0, (r.h - total) / 2);
    const barY = top + aboveH;
    for (const lane of [0, 1] as const) if (laneRows[lane]) placeLane(lane, laneRows[lane], barY, barY + barH);
    const cells: Rect[] = INDICATOR.map((_, i) => ({ x: x0 + i * cell, y: barY, w: cell, h: barH }));
    const nums = cells.map((c, i) => {
      const fill = INDICATOR[i];
      const color = contrast(COLORS.ink, fill) >= contrast("#ffffff", fill) ? COLORS.ink : "#ffffff";
      return kit.text(kit.measure, String(i), c.x + c.w / 2, c.y + c.h / 2, { size: Math.max(16, Math.min(28, cell * 0.42)), weight: 700, color, on: fill });
    });
    const rowA = barY + barH + underH + 10 + side * 0.65;
    const acidT = kit.text(kit.measure, "acidic", X(3), rowA, { size: side, weight: 700, color: COLORS.red });
    const alkT = kit.text(kit.measure, cell > 50 ? "alkaline (basic)" : "alkaline", X(11), rowA, { size: side, weight: 700, color: COLORS.purple });
    const arrowY = rowA + side * 0.75 + 6;
    const neutT = kit.text(kit.measure, "neutral", X(7), arrowY + side * 0.85, { size: side, weight: 700, color: COLORS.green });
    const texts = [...nums, ...labs.map((p) => p.t), acidT, alkT, neutT];
    const anchors: Record<string, Pt> = Object.fromEntries(cells.map((c, i): [string, Pt] => [`ph${i}`, centre(c)]));
    anchors.neutral = [X(7), barY + barH * 0.8];
    anchors.acidic = [X(2), barY + barH * 0.8];
    anchors.alkaline = [X(12), barY + barH * 0.8];
    for (const p of labs) {
      let k = camelName(p.m.label);
      while (k in anchors) k += "2";
      anchors[k] = [p.x, p.lane === 0 ? barY - 4 : barY + barH + 4];
    }
    const barRect: Rect = { x: x0, y: barY, w: barW, h: barH };
    return {
      bounds: union([barRect, ...texts.map((t) => t.rect)]), texts, hull: corners({ x: x0 - 2, y: barY - 2, w: barW + 4, h: barH + 4 }), anchors,
      draw: (c, pr) => {
        // Cells sweep in from 0 to 14, then the names and markers.
        cells.forEach((cr, i) => {
          const a = clamp01((pr * 1.5 - i / 15) * 4);
          if (a <= 0) return;
          c.globalAlpha = a;
          c.fillStyle = INDICATOR[i];
          c.beginPath();
          const rad = i === 0 ? [10, 0, 0, 10] : i === 14 ? [0, 10, 10, 0] : 0;
          c.roundRect(cr.x, cr.y, cr.w, cr.h, rad);
          c.fill();
          line(c, [[cr.x + cr.w, cr.y], [cr.x + cr.w, cr.y + cr.h]], PAPER, i === 14 ? 0 : 1.5);
          drawLabel(c, nums[i], a);
        });
        c.globalAlpha = 1;
        const late = clamp01((pr - 0.55) / 0.45);
        c.globalAlpha = late;
        // Neutral: a dark frame round the 7 cell.
        c.strokeStyle = COLORS.ink;
        c.lineWidth = 3;
        c.strokeRect(cells[7].x + 1.5, cells[7].y - 3, cells[7].w - 3, cells[7].h + 6);
        arrowLine(c, [[X(6.3), arrowY], [X(0) - cell * 0.3, arrowY]], COLORS.red, 3, 12);
        arrowLine(c, [[X(7.7), arrowY], [X(14) + cell * 0.3, arrowY]], COLORS.purple, 3, 12);
        for (const p of labs) {
          line(c, stem(p, barY, barY + barH), COLORS.grey, 2);
          if (p.lane === 0) poly(c, [[p.x, barY - 2], [p.x - 7, barY - 13], [p.x + 7, barY - 13]], COLORS.ink);
          else poly(c, [[p.x, barY + barH + 2], [p.x - 7, barY + barH + 13], [p.x + 7, barY + barH + 13]], COLORS.ink);
        }
        c.globalAlpha = 1;
        for (const t of [acidT, alkT, neutT, ...labs.map((p) => p.t)]) drawLabel(c, t, late);
      },
    };
  }, "full");
}

export const asset: Asset2d = {
  card,
  build: phScale,
  gallery: [
    "kit.phScale()",
    "const s = kit.phScale({markers: true}); kit.leader('neutral', s + '.ph7')",
    "kit.phScale({markers: ['vinegar', 'milk', {ph: 5.5, label: 'skin'}], slot: 'left'})",
    "const s = kit.phScale({markers: ['stomach acid', 'cola', 'rain', 'seawater', 'drain cleaner'], slot: 'top-left'}); kit.leader('strong acid', s + '.ph1')",
  ],
};
