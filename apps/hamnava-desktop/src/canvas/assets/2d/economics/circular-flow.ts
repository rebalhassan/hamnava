// The circular flow of income: firms and households trading through the market for goods and services (top)
// and the market for factors of production (bottom). Goods, services and factors go round one way (inner loop),
// money the other way (outer loop), with dots travelling along each flow.
import type { Asset2d } from "../../asset";
import type { AssetCard } from "../../card";
import { type Kit, type Place, type Pt, type Rect, type TextBox, COLORS, arrowLine, corners, drawLabel, line, partial, tint, union } from "../../../kit";
import { options, stage, str } from "./graph";

export const card: AssetCard = {
  id: "circular-flow",
  call: "kit.circularFlow",
  mode: "2d",
  kind: "part",
  domain: "economics",
  summary: "Circular flow of income: households and firms, goods and factor markets, money and goods flowing in opposite loops.",
  aliases: ["circular flow", "circular flow of income", "circular flow model", "how the economy works", "households and firms", "product market", "factor market", "flow of money"],
  answers: [
    "how does money move around the economy",
    "where does my salary come from and where does it go",
    "how do households and businesses depend on each other",
    "what is the difference between the product market and the factor market",
  ],
  anchors: [
    { name: "firms", note: "the firms box (businesses that make goods and services)" },
    { name: "households", note: "the households box (people who own labour, land and capital)" },
    { name: "productMarket", note: "the market for goods and services (top)" },
    { name: "factorMarket", note: "the market for factors of production (bottom)" },
    { name: "goodsSold", note: "goods and services going from firms to the product market" },
    { name: "goodsBought", note: "goods and services going from the product market to households" },
    { name: "spending", note: "households' spending going into the product market" },
    { name: "revenue", note: "firms' revenue coming from the product market" },
    { name: "factorsSold", note: "labour, land and capital going from households to the factor market" },
    { name: "factorsHired", note: "labour, land and capital going from the factor market to firms" },
    { name: "wages", note: "wages, rent and profit paid by firms into the factor market" },
    { name: "income", note: "income coming to households from the factor market" },
    { name: "key", note: "the colour key in the middle" },
  ],
  params: [
    { name: "money", note: "name of the money flows in the key, like 'dollars' or 'euros'", default: "'money'" },
  ],
  facts: "Two loops in opposite directions. Inner (real) loop, clockwise: firms sell goods and services through the product market to households; households sell labour, land and capital through the factor market to firms. Outer (money) loop, anticlockwise: households spend in the product market, which is firms' revenue; firms pay wages, rent and profit through the factor market, which is households' income.",
  example: "const e = kit.circularFlow(); kit.leader('your pay is a firm\\'s cost', e + '.income')",
};

const OWN = ["money"];
/** One-word names for the flows, when the picture is too small for the full ones. */
const SHORT: Record<string, string> = { "goods and services": "goods", "labour, land, capital": "factors", "wages, rent, profit": "wages" };

/** One flow: its name, its route (a polyline in board units) and whether it is money. */
interface Flow { id: string; text: string; money: boolean; pts: Pt[]; label: TextBox; at: Pt }

export function circularFlow(kit: Kit, raw?: unknown): string {
  const o = options(raw, "kit.circularFlow", OWN, "{money: 'dollars'}");
  const place = o as Place;
  const moneyName = str(o.money, "money", "money", 16);
  const [cMoney, cReal] = [COLORS.green, COLORS.blue];

  return kit.add("circularFlow", [raw], place, 3, (r) => {
    // A fixed 2.1 : 1 picture, as large as the place allows, centred in it.
    const w = Math.min(r.w, r.h * 2.1);
    const h = w / 2.1;
    const [x0, y0] = [r.x + (r.w - w) / 2, r.y + (r.h - h) / 2];
    const fs = Math.round(Math.min(24, Math.max(16, w / 46)));
    const s = Math.max(14, h * 0.05); // half the gap between a pair of flows
    const boxFs = Math.round(Math.min(30, Math.max(18, w / 36)));
    const text = (t: string, x: number, y: number, size: number, color: string, on = "", align: "left" | "center" | "right" = "center"): TextBox =>
      kit.text(kit.measure, t, x, y, { size, weight: 700, color, align, ...(on ? { on } : {}) });

    // The four boxes: agents at the sides, markets at the top and bottom.
    const agentW = w * 0.17;
    const agentH = h * 0.26;
    const marketW = w * 0.3;
    const marketH = Math.max(2 * s + 28, h * 0.2);
    const cx = x0 + w / 2;
    const top = y0 + fs * 1.6 + marketH / 2;
    const bottom = y0 + h - fs * 1.6 - marketH / 2;
    const midY = (top + bottom) / 2;
    const fx = x0 + agentW / 2 + 4;
    const hx = x0 + w - agentW / 2 - 4;
    const rect = (x: number, y: number, bw: number, bh: number): Rect => ({ x: x - bw / 2, y: y - bh / 2, w: bw, h: bh });
    const boxes = [
      { key: "firms", name: "Firms", r: rect(fx, midY, agentW, agentH), color: COLORS.copper },
      { key: "households", name: "Households", r: rect(hx, midY, agentW, agentH), color: COLORS.purple },
      { key: "productMarket", name: "Goods and services market", r: rect(cx, top, marketW, marketH), color: COLORS.teal },
      { key: "factorMarket", name: "Factor market", r: rect(cx, bottom, marketW, marketH), color: COLORS.teal },
    ];
    // A small picture names the top market by its shorter textbook name.
    const shorter: Record<string, string> = { "Goods and services market": "Product market" };
    const names = boxes.map((b) => {
      const fill = tint(b.color, 0.82);
      const [bx, by] = [b.r.x + b.r.w / 2, b.r.y + b.r.h / 2];
      // Shrink a long name to fit its box, down to 20 px; then try its shorter name.
      const fitName = (s: string, min: number): TextBox => {
        let size = boxFs;
        let fit = text(s, bx, by, size, COLORS.ink, fill);
        while (fit.rect.w > b.r.w - 16 && size > min) { size -= 1; fit = text(s, bx, by, size, COLORS.ink, fill); }
        return fit;
      };
      let fit = fitName(b.name, 20);
      if (fit.rect.w > b.r.w - 16 && shorter[b.name]) fit = fitName(shorter[b.name], 16);
      if (fit.rect.w > b.r.w - 4) fit.tooLong = true;
      return fit;
    });
    const [F, , P, M] = boxes.map((b) => b.r);
    const fTop = F.y;
    const fBot = F.y + F.h;
    const pL = P.x;
    const pR = P.x + P.w;
    const mL = M.x;
    const mR = M.x + M.w;

    // Each flow: an elbow from one box to the next. Inner (real) flows hug the centre; outer (money) flows run outside them.
    const routes: { id: string; text: string; money: boolean; pts: Pt[]; side: -1 | 1 }[] = [
      { id: "goodsSold", text: "goods and services", money: false, side: 1, pts: [[fx + s, fTop], [fx + s, top + s], [pL, top + s]] },
      { id: "revenue", text: "revenue", money: true, side: -1, pts: [[pL, top - s], [fx - s, top - s], [fx - s, fTop]] },
      { id: "goodsBought", text: "goods and services", money: false, side: 1, pts: [[pR, top + s], [hx - s, top + s], [hx - s, fTop]] },
      { id: "spending", text: "spending", money: true, side: -1, pts: [[hx + s, fTop], [hx + s, top - s], [pR, top - s]] },
      { id: "factorsSold", text: "labour, land, capital", money: false, side: -1, pts: [[hx - s, fBot], [hx - s, bottom - s], [mR, bottom - s]] },
      { id: "income", text: "income", money: true, side: 1, pts: [[mR, bottom + s], [hx + s, bottom + s], [hx + s, fBot]] },
      { id: "factorsHired", text: "labour, land, capital", money: false, side: -1, pts: [[mL, bottom - s], [fx + s, bottom - s], [fx + s, fBot]] },
      { id: "wages", text: "wages, rent, profit", money: true, side: 1, pts: [[fx - s, fBot], [fx - s, bottom + s], [mL, bottom + s]] },
    ];
    // Each name centred on its flow's horizontal run, on the side away from its partner.
    const flows: Flow[] = routes.map((f) => {
      const run = f.pts[1][1] === f.pts[2][1] ? [f.pts[1], f.pts[2]] : [f.pts[0], f.pts[1]];
      const mx = (run[0][0] + run[1][0]) / 2;
      const y = run[0][1];
      const room = Math.abs(run[1][0] - run[0][0]) - 8;
      const color = f.money ? cMoney : cReal;
      // Shrink to fit the run (it may overhang the corner a little); a small picture falls back to one word.
      const fitText = (s: string): TextBox => {
        let size = fs;
        let fit = text(s, mx, y + f.side * size * 0.85, size, color);
        while (fit.rect.w > room && size > 16) { size -= 1; fit = text(s, mx, y + f.side * size * 0.85, size, color); }
        return fit;
      };
      let fit = fitText(f.text);
      if (fit.rect.w > room + 40) fit = fitText(SHORT[f.text] ?? f.text);
      if (fit.rect.w > room + 40) fit.tooLong = true;
      return { ...f, label: fit, at: [mx, y] };
    });

    // The key in the middle: what each colour carries.
    const keyFs = Math.max(16, fs - 2);
    const keyX = cx - w * 0.11;
    const key = [
      { color: cMoney, t: text(`flow of ${moneyName}`, keyX + 40, midY - keyFs * 0.75, keyFs, cMoney, "", "left") },
      { color: cReal, t: text("goods, services, factors", keyX + 40, midY + keyFs * 0.75, keyFs, cReal, "", "left") },
    ];

    const texts = [...names, ...flows.map((f) => f.label), ...key.map((k) => k.t)];
    const anchors: Record<string, Pt> = {
      ...Object.fromEntries(boxes.map((b): [string, Pt] => [b.key, [b.r.x + b.r.w / 2, b.r.y + b.r.h / 2]])),
      ...Object.fromEntries(flows.map((f): [string, Pt] => [f.id, f.at])),
      key: [keyX + 14, midY],
    };
    // Lengths for the travelling dots.
    const lengthOf = (pts: Pt[]): number => pts.slice(1).reduce((a, q, i) => a + Math.hypot(q[0] - pts[i][0], q[1] - pts[i][1]), 0);

    return {
      bounds: union([{ x: x0, y: y0, w, h }, ...texts.map((t) => t.rect)]), texts, anchors,
      // The flows, the box outlines and the key's swatches, so notes may sit in the open middle and margins.
      strokes: [
        ...flows.map((f) => f.pts),
        ...boxes.map((b): Pt[] => [...corners(b.r), [b.r.x, b.r.y]]),
        ...key.map((k): Pt[] => [[keyX, k.t.rect.y + k.t.rect.h / 2], [keyX + 28, k.t.rect.y + k.t.rect.h / 2]]),
      ],
      draw: (c, p, t) => {
        const boxIn = stage(p, 0, 0.3);
        boxes.forEach((b, i) => {
          const fill = tint(b.color, 0.82);
          c.save();
          c.globalAlpha = boxIn;
          c.beginPath();
          c.roundRect(b.r.x, b.r.y, b.r.w, b.r.h, 14);
          c.fillStyle = fill;
          c.fill();
          c.strokeStyle = b.color;
          c.lineWidth = 3;
          c.stroke();
          c.restore();
          drawLabel(c, names[i], boxIn);
        });
        const flowIn = stage(p, 0.25, 0.85);
        for (const f of flows) {
          const color = f.money ? cMoney : cReal;
          // Stop the line short of the box it enters, so the head shows.
          const end = f.pts[f.pts.length - 1];
          const prev = f.pts[f.pts.length - 2];
          const d = Math.hypot(end[0] - prev[0], end[1] - prev[1]) || 1;
          const pts: Pt[] = [...f.pts.slice(0, -1), [end[0] - ((end[0] - prev[0]) / d) * 4, end[1] - ((end[1] - prev[1]) / d) * 4]];
          arrowLine(c, partial(pts, flowIn), color, 3.5, 13);
          drawLabel(c, f.label, stage(p, 0.6, 0.9));
          // Two dots travelling along each flow once it is drawn.
          if (p >= 1) {
            const len = lengthOf(pts);
            for (const k of [0, 0.5]) {
              const u = ((t * 70) / len + k) % 1;
              const q = partial(pts, u).pop() as Pt;
              c.beginPath();
              c.arc(q[0], q[1], 5, 0, Math.PI * 2);
              c.fillStyle = color;
              c.fill();
            }
          }
        }
        const keyIn = stage(p, 0.8, 1);
        for (const k of key) {
          const y = k.t.rect.y + k.t.rect.h / 2;
          c.save();
          c.globalAlpha = keyIn;
          line(c, [[keyX, y], [keyX + 28, y]], k.color, 4);
          c.restore();
          drawLabel(c, k.t, keyIn);
        }
      },
    };
  }, "full", true, true);
}


export const asset: Asset2d = {
  card,
  build: circularFlow,
  gallery: [
    "kit.circularFlow({money: 'dollars'})",
    "kit.circularFlow({slot: 'left-half'})",
    "const e = kit.circularFlow(); kit.title('Who pays whom'); kit.leader('you buy what firms make', e + '.spending'); kit.leader('firms hire your work', e + '.factorsHired'); kit.leader('and pay you for it', e + '.income')",
  ],
};
